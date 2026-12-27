#![forbid(unsafe_code)]

use assert_cmd::Command;
use serde_json::Value;
use std::{collections::BTreeSet, error::Error, fmt::Write as _, fs, path::Path};
use tempfile::{TempDir, tempdir};

type TestResult = Result<(), Box<dyn Error>>;

fn write_file(repo: &Path, rel: &str, content: &str) -> TestResult {
    let full = repo.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(full, content)?;
    Ok(())
}

fn indexed(files: &[(&str, &str)]) -> Result<TempDir, Box<dyn Error>> {
    let repo = tempdir()?;
    for (rel, body) in files {
        write_file(repo.path(), rel, body)?;
    }
    Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(["index", "--repo"])
        .arg(repo.path())
        .assert()
        .success();
    Ok(repo)
}

fn run_stdout(repo: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(args)
        .arg("--repo")
        .arg(repo)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    Ok(String::from_utf8(output)?)
}

fn body_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| !line.starts_with("-- ") && !line.starts_with("showing "))
        .collect()
}

fn body_bytes(text: &str) -> usize {
    body_lines(text).iter().map(|line| line.len() + 1).sum()
}

#[test]
fn outline_groups_namespace_class_methods_and_top_level_function() -> TestResult {
    let php = "\
<?php
namespace Stock {
    class Service {
        public function open(int $quantity): int { return $quantity; }
        public function buy(string $date): string { return $date; }
    }
}
namespace {
    function helper(): void {}
}
";
    let repo = indexed(&[("src/stock/service.php", php)])?;
    let out = run_stdout(repo.path(), &["outline", "src/stock/service.php"])?;
    let expected = "\
src/stock/service.php
2 namespace Stock  namespace Stock {
in Stock
3 class Service  class Service {
in Stock.Service
4 method open  public function open(int $quantity): int { return $quantity; }
5 method buy  public function buy(string $date): string { return $date; }
in (top level)
9 function helper  function helper(): void {}
-- 5 definitions, generation 1
";
    assert_eq!(out, expected);
    Ok(())
}

#[test]
fn outline_tracks_nested_classes_going_in_and_back_out() -> TestResult {
    let cs = "\
class Outer {
    void Before() {}
    class Inner {
        void Inside() {}
    }
    void After() {}
}
class Sibling {}
";
    let repo = indexed(&[("nested.cs", cs)])?;
    let out = run_stdout(repo.path(), &["outline", "nested.cs"])?;
    let expected = "\
nested.cs
1 class Outer  class Outer {
in Outer
2 method Before  void Before() {}
3 class Inner  class Inner {
in Outer.Inner
4 method Inside  void Inside() {}
in Outer
6 method After  void After() {}
in (top level)
8 class Sibling  class Sibling {}
-- 6 definitions, generation 1
";
    assert_eq!(out, expected);
    Ok(())
}

#[test]
fn outline_empty_file_and_unknown_file_stay_unchanged() -> TestResult {
    let repo = indexed(&[("empty.rs", "// no definitions here\n")])?;
    let empty = run_stdout(repo.path(), &["outline", "empty.rs"])?;
    assert_eq!(empty, "-- 0 definitions in empty.rs, generation 1\n");

    let missing = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(["outline", "missing.rs", "--repo"])
        .arg(repo.path())
        .assert()
        .failure()
        .get_output()
        .clone();
    assert!(missing.stdout.is_empty());
    assert!(!missing.stderr.is_empty());
    Ok(())
}

#[test]
fn outline_escapes_control_characters_to_one_line() -> TestResult {
    let src = "fn ctrl() { /* \x1b[31m\t */ }\n";
    let repo = indexed(&[("ctrl.rs", src)])?;
    let out = run_stdout(repo.path(), &["outline", "ctrl.rs"])?;
    let lines: Vec<_> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert_eq!(lines[0], "ctrl.rs");
    assert_eq!(
        lines[1],
        "1 function ctrl  fn ctrl() { /* \\u{1b}[31m\\u{9} */ }"
    );
    assert_eq!(lines[2], "-- 1 definition, generation 1");
    Ok(())
}

fn forty_methods_repo() -> Result<(TempDir, &'static str), Box<dyn Error>> {
    let path = "src/Domain/Inventory/Services/WarehouseStockLedgerService.cs";
    let mut cs = String::from(
        "namespace Warehouse.Inventory.Services.Adjustments;\npublic sealed class StockLedgerService {\n",
    );
    for i in 0..40 {
        writeln!(cs, "    public int Open{i:02}(int id) => id;")?;
    }
    cs.push_str("}\n");
    Ok((indexed(&[(path, &cs)])?, path))
}

#[test]
fn outline_budgets_from_20_to_3000_stay_within_budget_without_half_rows() -> TestResult {
    let (repo, path) = forty_methods_repo()?;
    let full = run_stdout(
        repo.path(),
        &["outline", path, "--limit", "100", "--budget", "65536"],
    )?;
    let valid_lines: BTreeSet<&str> = body_lines(&full).into_iter().collect();

    for budget in [20, 40, 80, 120, 200, 350, 600, 1_000, 1_500, 2_000, 3_000] {
        let budget_arg = budget.to_string();
        let out = run_stdout(
            repo.path(),
            &["outline", path, "--limit", "100", "--budget", &budget_arg],
        )?;
        let bytes = body_bytes(&out);
        assert!(bytes <= budget, "budget={budget} bytes={bytes}\n{out}");
        for line in body_lines(&out) {
            assert!(
                valid_lines.contains(line),
                "budget={budget} unexpected/half line: {line:?}\n{out}"
            );
        }
        let footer = out.lines().last().unwrap_or("");
        let cut = out.len() < full.len();
        if cut {
            assert!(
                out.starts_with("showing "),
                "budget={budget} missing cut notice:\n{out}"
            );
            assert!(
                footer.contains("(truncated: budget)"),
                "budget={budget} missing truncation in footer:\n{out}"
            );
        } else {
            assert!(
                !out.starts_with("showing "),
                "budget={budget} unexpected notice:\n{out}"
            );
        }
    }
    Ok(())
}

#[test]
fn outline_40_methods_with_60_char_qualified_names_within_45_percent() -> TestResult {
    let (repo, path) = forty_methods_repo()?;
    let compact = run_stdout(
        repo.path(),
        &["outline", path, "--limit", "100", "--budget", "65536"],
    )?;
    let json_text = run_stdout(
        repo.path(),
        &[
            "outline", path, "--limit", "100", "--budget", "65536", "--format", "json",
        ],
    )?;
    let json: Value = serde_json::from_str(&json_text)?;
    let results = json["results"].as_array().ok_or("missing results")?;
    let methods = results
        .iter()
        .filter(|r| r["kind"] == "method")
        .collect::<Vec<_>>();
    assert_eq!(methods.len(), 40);
    assert!(
        methods
            .iter()
            .all(|m| m["qualified_name"].as_str().is_some_and(|q| q.len() >= 60))
    );

    let ungrouped_bytes: usize = results
        .iter()
        .map(|r| {
            format!(
                "{}:{}:{}: {} {}  {}\n",
                r["path"].as_str().unwrap_or(""),
                r["line"],
                r["column"],
                r["kind"].as_str().unwrap_or(""),
                r["qualified_name"].as_str().unwrap_or(""),
                r["signature"].as_str().unwrap_or(""),
            )
            .len()
        })
        .sum();
    let compact_bytes = body_bytes(&compact);
    assert!(
        compact_bytes * 100 <= ungrouped_bytes * 45,
        "compact={compact_bytes} ungrouped={ungrouped_bytes} ({:.1}%)",
        compact_bytes as f64 * 100.0 / ungrouped_bytes as f64
    );
    Ok(())
}
