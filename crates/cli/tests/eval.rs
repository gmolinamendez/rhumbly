#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{env, fs, path::Path, time::Duration};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use tempfile::tempdir;

const BYTE_BUDGET: u64 = 512;

fn rhumbly(args: &[&str]) -> Command {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut process = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    process.current_dir(root).arg("eval").args(args);
    process
}

fn read_report(path: &Path) -> Value {
    let bytes = fs::read(path).expect("read evaluation report");
    serde_json::from_slice(&bytes).expect("parse evaluation report")
}

fn assert_byte_accounting(output: &Value) {
    let source_bytes: u64 = output["spans"]
        .as_array()
        .expect("returned spans")
        .iter()
        .map(|span| {
            let start = span["start_byte"].as_u64().expect("span start");
            let end = span["end_byte"].as_u64().expect("span end");
            end.checked_sub(start).expect("ordered span offsets")
        })
        .sum();

    assert!(source_bytes <= BYTE_BUDGET);
    assert_eq!(output["emitted_bytes"], source_bytes);
    assert_eq!(output["token_estimate"], source_bytes.div_ceil(3));
    assert_eq!(output["token_estimate_method"], "bytes_div_3_ceil");
}

#[test]
fn development_run_writes_labeled_reports_and_reproduction_command() {
    let directory = tempdir().expect("create temporary directory");
    let output = directory.path().join("reports");
    rhumbly(&[
        "run",
        "--suite",
        "dev",
        "--tools",
        "rhumbly,ripgrep",
        "--budget",
        &BYTE_BUDGET.to_string(),
        "--seed",
        "42",
    ])
    .arg("--out")
    .arg(&output)
    .assert()
    .success()
    .stderr(predicate::str::contains(
        "dev signal only — not a publishable result (see rhumbly-eval claim gate)",
    ));

    let environment = read_report(&output.join("env.json"));
    assert_eq!(environment["signal"], "development");
    let build_profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    assert_eq!(environment["rhumbly_build_profile"], build_profile);
    for tool in ["rhumbly", "ripgrep"] {
        assert!(
            environment["cache_state"][tool].is_string(),
            "{tool} cache state"
        );
    }
    assert_eq!(
        read_report(&output.join("summary.json"))["signal"],
        "development"
    );
    assert_reproduction_command(&output);
    assert_query_reports(&output);
}

fn assert_reproduction_command(output: &Path) {
    let reproduction = fs::read_to_string(output.join("commands.txt"))
        .expect("read reproduction command")
        .replace('\'', "");
    for option in [
        "eval run",
        "--suite dev",
        "--tools rhumbly,ripgrep",
        &format!("--budget {BYTE_BUDGET}"),
        "--seed 42",
    ] {
        assert!(
            reproduction.contains(option),
            "missing {option:?} in {reproduction:?}"
        );
    }
}

fn assert_query_reports(output: &Path) {
    let queries = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../eval/queries/dev.jsonl"),
    )
    .expect("read fixture queries");
    let mut completed_rhumbly_query = false;
    let mut ripgrep_returned_spans = false;
    for line in queries.lines().filter(|line| !line.trim().is_empty()) {
        let query: Value = serde_json::from_str(line).expect("parse fixture query");
        let id = query["id"].as_str().expect("fixture query ID");
        for tool in ["rhumbly", "ripgrep"] {
            let raw = read_report(&output.join(format!("raw/{tool}/{id}.json")));
            assert_eq!(raw["signal"], "development", "artifact for {tool}/{id}");
            if raw["status"] == "ok" {
                assert_byte_accounting(&raw["output"]);
                completed_rhumbly_query |= tool == "rhumbly";
                ripgrep_returned_spans |= tool == "ripgrep"
                    && raw["output"]["spans"]
                        .as_array()
                        .is_some_and(|spans| !spans.is_empty());
            }
        }
    }
    assert!(
        completed_rhumbly_query,
        "Rhumbly should complete at least one dev query"
    );
    let real_rg_available = Command::new("rg")
        .arg("--version")
        .timeout(Duration::from_secs(2))
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout.starts_with(b"ripgrep "));
    assert!(
        real_rg_available || env::var_os("RHUMBLY_EVAL_REQUIRE_RG").is_none(),
        "rg is required for the real baseline accounting check"
    );
    if real_rg_available {
        assert!(
            ripgrep_returned_spans,
            "available ripgrep should return spans for a dev query"
        );
    }
}

#[test]
fn holdout_run_exits_two_without_creating_an_output_directory() {
    let directory = tempdir().expect("create temporary directory");
    let output = directory.path().join("reports");

    rhumbly(&["run", "--suite", "holdout"])
        .arg("--out")
        .arg(&output)
        .assert()
        .code(2)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("locked").and(predicate::str::contains("protocol")));

    assert!(!output.exists());
}

#[test]
fn checked_in_holdout_matches_its_lock() {
    rhumbly(&["holdout", "check"]).assert().success();
}

#[test]
fn checked_in_corpus_manifest_validates() {
    rhumbly(&["corpus", "check"]).assert().success();
}

#[test]
fn run_rejects_a_relative_ripgrep_executable_path() {
    let directory = tempdir().expect("create temporary directory");
    let output = directory.path().join("reports");

    rhumbly(&[
        "run",
        "--suite",
        "dev",
        "--tools",
        "ripgrep",
        "--rg-path",
        "bin/rg",
    ])
    .arg("--out")
    .arg(&output)
    .assert()
    .code(1)
    .stdout(predicate::str::is_empty())
    .stderr(predicate::str::contains("absolute"));

    assert!(!output.exists());
}

#[cfg(unix)]
#[test]
fn run_uses_the_explicit_absolute_ripgrep_executable() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempdir().expect("create temporary directory");
    let output = directory.path().join("reports");
    let executable = directory.path().join("custom-rg");
    fs::write(
        &executable,
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf 'ripgrep 14.1.1\\n'; else exit 1; fi\n",
    )
    .expect("write fake executable");
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))
        .expect("make fake executable runnable");

    rhumbly(&["run", "--suite", "dev", "--tools", "ripgrep", "--rg-path"])
        .arg(&executable)
        .arg("--out")
        .arg(&output)
        .env("PATH", directory.path())
        .assert()
        .success();

    let environment = read_report(&output.join("env.json"));
    assert_eq!(environment["tool_versions"]["ripgrep"], "ripgrep 14.1.1");
}

#[test]
fn reproduction_uses_a_relative_working_directory_and_redacts_home_paths() {
    let home = tempdir().expect("create synthetic home");
    let output = home.path().join("reports");

    rhumbly(&["run", "--suite", "dev", "--tools", "rhumbly"])
        .arg("--out")
        .arg(&output)
        .env("HOME", home.path())
        .assert()
        .success();

    let reproduction =
        fs::read_to_string(output.join("commands.txt")).expect("read reproduction command");
    let home_path = home.path().to_str().expect("synthetic home path");
    assert!(reproduction.contains("~/'reports'"));
    assert!(!reproduction.contains(home_path));

    let environment = fs::read_to_string(output.join("env.json")).expect("read environment report");
    assert!(!environment.contains(home_path));
    assert_eq!(read_report(&output.join("env.json"))["cwd"], ".");
}
