#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]
//! Budgets are charged for the rendered format, stay hard limits, and a cut is announced first.

use std::{fmt::Write as _, fs, path::Path};

use assert_cmd::Command;
use serde_json::Value;
use tempfile::{TempDir, tempdir};

const CALLERS: usize = 50;
const COMMANDS: [&[&str]; 10] = [
    &["callers", "RecordMovement"],
    &["refs", "RecordMovement"],
    &["callees", "ProcessPendingInventoryAdjustments"],
    &["outline", LEDGER],
    &["search", "RecordMovement"],
    &["symbol", "Describe", "--snippet"],
    &["path", "AdjustInventoryForWarehouse1", "RecordMovement"],
    &["path", "Describe", "Describe"],
    &["symbol", "InventoryAdjustmentCoordinator", "--source"],
    &["symbol", "Describe", "--source"],
];
const LEDGER: &str = "src/Warehouse/Inventory/Services/InventoryLedgerService.cs";

fn run(repo: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(args)
        .arg("--repo")
        .arg(repo)
        .assert()
        .success();
    String::from_utf8(output.get_output().stdout.clone()).expect("utf-8 output")
}

/// One ledger with 41 members, 50 callers in separate methods and one method with 15 calls.
fn warehouse() -> TempDir {
    let repo = tempdir().expect("create workspace");
    let services = repo.path().join("src/Warehouse/Inventory/Services");
    fs::create_dir_all(&services).expect("create directories");
    let mut ledger = String::from("public sealed class InventoryLedgerService {\n");
    ledger.push_str("  public void RecordMovement(int productId, decimal quantity) { }\n");
    for index in 0..39 {
        writeln!(
            ledger,
            "  public decimal CalculateAvailableQuantity{index}(int productId, int warehouseId) => productId;"
        )
        .expect("write member");
    }
    ledger.push_str("}\n");
    fs::write(repo.path().join(LEDGER), ledger).expect("write ledger");
    let mut callers = String::from("public sealed class InventoryAdjustmentCoordinator {\n");
    for index in 0..CALLERS {
        writeln!(
            callers,
            "  public void AdjustInventoryForWarehouse{index}(int productId) {{ ledger.RecordMovement(productId, quantity: {index}); }}\n  public string Describe() => \"{index}\";"
        )
        .expect("write caller");
    }
    callers.push_str("  public void ProcessPendingInventoryAdjustments(int productId) {\n");
    for index in 0..15 {
        writeln!(
            callers,
            "    var total{index} = ledger.CalculateAvailableQuantity{index}(productId, warehouseId: {index});"
        )
        .expect("write call");
    }
    callers.push_str("  }\n}\n");
    fs::write(services.join("InventoryAdjustmentCoordinator.cs"), callers).expect("write callers");
    run(repo.path(), &["index"]);
    repo
}

/// Result lines of compact output, without the notice above them and the footer below.
fn body(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| {
            !["-- ", "showing ", "the source "]
                .iter()
                .any(|metadata| line.starts_with(metadata))
        })
        .collect()
}

#[test]
fn the_default_budget_returns_every_result_that_fits_in_compact_output() {
    let repo = warehouse();
    // Grouped callers print definition + heading + file + callers; refs omit definition.
    // Grouped callees print definition + heading + one row per distinct callee.
    // Grouped outline prints path + `in CONTAINER` + definitions.
    for (args, expected) in [
        (COMMANDS[0], CALLERS + 3),
        (COMMANDS[1], CALLERS + 2),
        (COMMANDS[2], 15 + 2),
        (COMMANDS[3], 41 + 2),
        (COMMANDS[4], CALLERS + 1),
    ] {
        let mut args = args.to_vec();
        args.extend(["--limit", "60"]);
        let text = run(repo.path(), &args);
        assert_eq!(body(&text).len(), expected, "{args:?}\n{text}");
        assert!(!text.contains("showing "), "{args:?}\n{text}");
    }
}

#[test]
fn the_byte_budget_is_a_hard_limit_in_every_format() {
    let repo = warehouse();
    for args in COMMANDS {
        for budget in [300_usize, 1_500, 6_000, 16_384] {
            let budget_text = budget.to_string();
            for format in ["compact", "json", "jsonl"] {
                let mut args = args.to_vec();
                args.extend(["--budget", &budget_text, "--format", format]);
                let text = run(repo.path(), &args);
                let bytes = match format {
                    "compact" => body(&text).iter().map(|line| charged(line)).sum(),
                    _ => array_bytes(&text, format == "json"),
                };
                assert!(bytes <= budget, "{args:?}: {bytes}");
            }
        }
    }
}

/// Bytes of a compact line that belong to the budget. The fixed sentence of a notice does not,
/// but the definitions listed in it do.
fn charged(line: &str) -> usize {
    const NOTICE_SENTENCE: usize = 160;
    if line.starts_with('`') {
        line.len().saturating_sub(NOTICE_SENTENCE)
    } else {
        line.len() + 1
    }
}

/// Bytes of the result and root definition arrays as they are printed.
fn array_bytes(text: &str, pretty: bool) -> usize {
    let report: Value = serde_json::from_str(text).expect("parse report");
    ["results", "targets", "definitions"]
        .iter()
        .filter_map(|key| report.get(key))
        // The role, name and count of an ambiguous endpoint are metadata; its list is charged.
        .chain(
            report["endpoints"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|endpoint| &endpoint["definitions"])
                .filter(|list| list.as_array().is_some_and(|list| !list.is_empty())),
        )
        .map(|array| {
            if !pretty {
                return array.to_string().len();
            }
            let alone = serde_json::to_string_pretty(array).expect("serialize array");
            alone.len() + 2 * alone.matches('\n').count()
        })
        .sum()
}

#[test]
fn a_cut_is_announced_first_and_the_suggested_flags_return_everything() {
    let repo = warehouse();
    for (args, flag, (compact_bound, json_bound), total) in [
        (COMMANDS[0], "--budget", (1_500, 12_000), CALLERS),
        (COMMANDS[0], "--limit", (7, 7), CALLERS),
        (COMMANDS[1], "--budget", (1_500, 9_000), CALLERS),
        (COMMANDS[2], "--budget", (2_000, 6_000), 15),
        (COMMANDS[3], "--limit", (6, 6), 41),
        (COMMANDS[3], "--budget", (1_500, 4_500), 41),
        (COMMANDS[5], "--limit", (6, 6), CALLERS),
        (COMMANDS[8], "--budget", (1_500, 4_500), 1),
        (COMMANDS[9], "--budget", (1_500, 4_500), CALLERS),
    ] {
        for (format, bound) in [("compact", compact_bound), ("json", json_bound)] {
            let mut cut_args = args.to_vec();
            let bound = bound.to_string();
            cut_args.extend([flag, &bound]);
            cut_args.extend(["--format", format]);
            let notice = notice(&run(repo.path(), &cut_args), format);
            assert!(
                notice.starts_with("showing ") && notice.contains(&format!(" of {total} ")),
                "{cut_args:?}: {notice}"
            );
            let (_, advice) = notice.split_once("use ").unwrap_or_default();
            assert!(!advice.is_empty(), "{cut_args:?}: {notice}");
            let mut full = args.to_vec();
            full.extend(["--format", format]);
            full.extend(advice.split_whitespace());
            let text = run(repo.path(), &full);
            assert!(!text.contains("showing "), "{full:?}\n{text}");
        }
    }
}

fn notice(text: &str, format: &str) -> String {
    if format == "compact" {
        return text.lines().next().expect("first line").to_owned();
    }
    let report: Value = serde_json::from_str(text).expect("parse report");
    let notice = report["notices"][0].as_str().expect("notice").to_owned();
    assert!(text.find("\"notices\"") < text.find("\"results\""));
    notice
}

#[test]
fn a_search_that_stops_early_does_not_claim_an_exact_total() {
    let repo = warehouse();
    let text = run(repo.path(), &["search", "productId", "--limit", "5"]);
    let first = text.lines().next().expect("first line");
    assert!(first.starts_with("showing 5 of at least "), "{first}");
    assert!(first.contains("--limit"), "{first}");
}

#[test]
fn architecture_announces_how_many_modules_the_limit_dropped() {
    let repo = tempdir().expect("create workspace");
    for index in 0..6 {
        let module = repo.path().join(format!("module{index}"));
        fs::create_dir(&module).expect("create module");
        fs::write(module.join("lib.rs"), "fn run() {}\n").expect("write module");
    }
    run(repo.path(), &["index"]);

    let cut = run(repo.path(), &["architecture", "--limit", "4"]);
    assert_eq!(
        cut.lines().next(),
        Some("showing 4 of 6 modules, in path order; use --limit 6"),
        "{cut}"
    );
    let json = run(
        repo.path(),
        &["architecture", "--limit", "4", "--format", "json"],
    );
    let report: Value = serde_json::from_str(&json).expect("parse report");
    assert_eq!(report["coverage"]["modules"], 6);
    assert_eq!(
        report["notices"][0],
        "showing 4 of 6 modules, in path order; use --limit 6"
    );

    let full = run(repo.path(), &["architecture", "--limit", "6"]);
    assert!(!full.contains("showing "), "{full}");
}

#[test]
fn a_definition_that_does_not_fit_is_not_counted_as_a_result() {
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join("lib.rs"), "fn lonely() {}\n").expect("write source");
    run(repo.path(), &["index"]);
    for (command, format) in [
        ("callers", "compact"),
        ("callers", "json"),
        ("callees", "compact"),
    ] {
        let text = run(
            repo.path(),
            &[command, "lonely", "--budget", "20", "--format", format],
        );
        let notice = notice(&text, format);
        assert_eq!(
            notice,
            "the budget does not fit every definition of `lonely`, so its calls were not all checked; raise --budget above 20",
            "{command} {format}"
        );
    }
}

#[test]
fn a_call_that_lost_targets_is_not_announced_as_a_whole_answer() {
    let repo = tempdir().expect("create workspace");
    let mut source = String::from("fn entry(item: Item) { item.save(); }\n");
    for index in 0..4 {
        writeln!(
            source,
            "struct Owner{index};\nimpl Owner{index} {{ fn save(&self) {{}} }}"
        )
        .expect("write owner");
    }
    fs::write(repo.path().join("lib.rs"), source).expect("write source");
    run(repo.path(), &["index"]);
    let args = ["callees", "entry", "--all-candidates"];
    let whole = run(repo.path(), &args);
    assert_eq!(whole.matches("Owner").count(), 4, "{whole}");

    let cut = (200..1_000)
        .step_by(20)
        .map(|budget| {
            let budget = budget.to_string();
            let mut args = args.to_vec();
            args.extend(["--budget", &budget]);
            run(repo.path(), &args)
        })
        .find(|text| (1..4).contains(&text.matches("Owner").count()))
        .expect("a budget that cuts targets");
    assert!(
        cut.starts_with("showing 1 of 1 calls, not all with every target (stopped by budget); raise --budget above "),
        "{cut}"
    );
}
