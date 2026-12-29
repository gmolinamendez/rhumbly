#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use assert_cmd::Command;
use serde_json::Value;
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir_in};

fn secure_dir() -> TempDir {
    let parent = std::env::var_os("RHUMBLY_TEST_SECURE_TOOL_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .or_else(|| std::env::var_os("USERPROFILE"))
        .expect("set RHUMBLY_TEST_SECURE_TOOL_DIR, HOME or USERPROFILE to a trusted directory");
    tempdir_in(parent).expect("create trusted trace fixture")
}

fn git(repo: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.join("absent-git-config"))
        .args([
            "-c",
            "user.name=Rhumbly Tests",
            "-c",
            "user.email=rhumbly@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .expect("run Git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Windows separators must be escaped inside a JSON string.
fn json_escaped(path: &Path) -> String {
    let quoted = Value::from(path.to_string_lossy()).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

fn rhumbly(args: &[&str], repo: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.args(args).arg("--repo").arg(repo);
    command
}

#[test]
fn trace_ingest_maps_rust_and_javascript_and_marks_changed_files_stale() {
    let directory = secure_dir();
    let repo = directory.path();
    let rust_file = repo.join("src/main.rs");
    let js_file = repo.join("web/app.js");
    fs::create_dir_all(rust_file.parent().expect("Rust parent")).expect("create Rust dir");
    fs::create_dir_all(js_file.parent().expect("JS parent")).expect("create JS dir");
    fs::write(&rust_file, "fn main() {}\n").expect("write Rust fixture");
    fs::write(&js_file, "function run() {}\n").expect("write JavaScript fixture");
    git(repo, &["init", "-q"]);
    git(repo, &["add", "src/main.rs", "web/app.js"]);
    git(repo, &["commit", "-q", "-m", "trace fixture"]);

    rhumbly(&["index"], repo).assert().success();
    let rust_trace = include_str!("fixtures/traces/rust.json")
        .replace("__RUST_PATH__", &json_escaped(&rust_file));
    let rust_trace_file = repo.join("rust-trace.json");
    fs::write(&rust_trace_file, rust_trace).expect("write Rust OTLP fixture");
    rhumbly(
        &[
            "traces",
            "ingest",
            rust_trace_file.to_str().expect("trace path"),
        ],
        repo,
    )
    .assert()
    .success();
    let duplicate = rhumbly(
        &[
            "traces",
            "ingest",
            rust_trace_file.to_str().expect("trace path"),
            "--format",
            "json",
        ],
        repo,
    )
    .assert()
    .success()
    .get_output()
    .stdout
    .clone();
    let duplicate: Value = serde_json::from_slice(&duplicate).expect("parse duplicate ingest");
    assert_eq!(duplicate["already_ingested"], true);
    let js_trace = include_str!("fixtures/traces/javascript.json")
        .replace("__JS_PATH__", &json_escaped(&js_file));
    let js_trace_file = repo.join("javascript-trace.json");
    fs::write(&js_trace_file, js_trace).expect("write JavaScript OTLP fixture");
    rhumbly(
        &[
            "traces",
            "ingest",
            js_trace_file.to_str().expect("trace path"),
        ],
        repo,
    )
    .assert()
    .success();

    let listed = rhumbly(&["traces", "list", "--format", "json"], repo)
        .output()
        .expect("list traces");
    assert!(listed.status.success());
    let report: Value = serde_json::from_slice(&listed.stdout).expect("parse trace report");
    assert_eq!(report["schema"], "rhumbly.traces.list.v1");
    assert_eq!(report["evidence_kind"], "observed_runtime");
    let observations = report["observations"].as_array().expect("observation rows");
    assert_eq!(observations.len(), 2);
    assert!(
        observations
            .iter()
            .all(|observation| observation["certainty"] == "inferred"),
        "{report}"
    );
    assert!(
        observations.iter().all(|observation| {
            observation["evidence_kind"] == "observed_runtime"
                && observation["snapshot_id"].is_number()
                && observation["file_hash"]
                    .as_str()
                    .is_some_and(|hash| hash.len() == 64)
                && observation["byte_range"]
                    .as_array()
                    .is_some_and(|range| range.len() == 2 && range.iter().all(Value::is_number))
                && observation["extractor"]
                    .as_str()
                    .is_some_and(|value| !value.is_empty())
        }),
        "{report}"
    );
    assert!(
        !String::from_utf8_lossy(&listed.stdout).contains("must-not-be-stored"),
        "unapproved span attributes must not be persisted"
    );
    let callees = rhumbly(&["callees", "main", "--format", "json"], repo)
        .output()
        .expect("query callees");
    assert!(callees.status.success());
    let report: Value = serde_json::from_slice(&callees.stdout).expect("parse callees");
    assert_eq!(report["observed"]["evidence_kind"], "observed_runtime");
    assert_eq!(
        report["observed"]["observations"]
            .as_array()
            .map_or(0, Vec::len),
        1
    );

    fs::write(&rust_file, "fn main() { let changed = true; }\n").expect("change Rust file");
    let impact = rhumbly(&["impact", "--format", "json"], repo)
        .output()
        .expect("query impact");
    assert!(impact.status.success());
    let report: Value = serde_json::from_slice(&impact.stdout).expect("parse impact");
    assert_eq!(report["observed"]["evidence_kind"], "observed_runtime");
    assert_eq!(report["observed"]["observations"][0]["stale"], true);
    let stale = rhumbly(&["traces", "list", "--format", "json"], repo)
        .output()
        .expect("list stale traces");
    assert!(stale.status.success());
    let report: Value = serde_json::from_slice(&stale.stdout).expect("parse stale report");
    assert!(
        report["observations"]
            .as_array()
            .expect("observation rows")
            .iter()
            .any(|observation| observation["stale"] == true)
    );
    rhumbly(&["traces", "list", "--strict"], repo)
        .assert()
        .failure();
    rhumbly(&["index"], repo).assert().success();
    let stale_after_index = rhumbly(&["traces", "list", "--format", "json"], repo)
        .output()
        .expect("list observations after reindex");
    let report: Value =
        serde_json::from_slice(&stale_after_index.stdout).expect("parse stale report");
    assert!(
        report["observations"]
            .as_array()
            .expect("observation rows")
            .iter()
            .any(|observation| observation["stale"] == true)
    );
}

fn trace(span_id: &str, name: &str, start: u64) -> String {
    serde_json::json!({"resourceSpans": [{"scopeSpans": [{"spans": [{
        "spanId": span_id,
        "name": name,
        "startTimeUnixNano": start.to_string(),
        "endTimeUnixNano": (start + 1).to_string(),
        "attributes": [
            {"key": "code.filepath", "value": {"stringValue": "main.rs"}},
            {"key": "code.lineno", "value": {"intValue": "1"}}
        ]
    }]}]}]})
    .to_string()
}

fn ingest(repo: &Path, file: &Path) -> assert_cmd::assert::Assert {
    rhumbly(
        &["traces", "ingest", file.to_str().expect("trace path")],
        repo,
    )
    .assert()
}

#[test]
fn traces_refuse_an_index_bound_to_another_workspace() {
    let directory = secure_dir();
    let original = directory.path().join("original");
    let relocated = directory.path().join("relocated");
    let trace_file = directory.path().join("trace.json");
    fs::create_dir(&original).expect("create workspace");
    fs::write(original.join("main.rs"), "fn main() {}\n").expect("write source");
    fs::write(&trace_file, trace("01", "main", 10)).expect("write trace");
    rhumbly(&["index"], &original).assert().success();
    fs::rename(&original, &relocated).expect("move workspace with its index");

    ingest(&relocated, &trace_file).failure();
    let listed = rhumbly(&["traces", "list"], &relocated)
        .output()
        .expect("list traces");
    assert!(!listed.status.success());
    assert!(String::from_utf8_lossy(&listed.stderr).contains("another workspace"));

    fs::rename(&relocated, &original).expect("restore workspace");
    let listed = rhumbly(&["traces", "list", "--format", "json"], &original)
        .output()
        .expect("list traces after restoring");
    let report: Value = serde_json::from_slice(&listed.stdout).expect("parse trace report");
    assert_eq!(report["observations"], serde_json::json!([]));
}

#[test]
fn indexed_symbol_names_are_kept_and_staleness_is_judged_per_row() {
    let directory = secure_dir();
    let repo = directory.path().join("repo");
    let source = repo.join("main.rs");
    let trace_file = directory.path().join("trace.json");
    // Fails the identifier heuristic, so only the indexed symbol can justify keeping it.
    let symbol = "report_2026_12_22_totals";
    fs::create_dir(&repo).expect("create workspace");
    fs::write(&source, format!("fn {symbol}() {{}}\n")).expect("write source");
    rhumbly(&["index"], &repo).assert().success();
    fs::write(&trace_file, trace("01", symbol, 20)).expect("write newer trace");
    ingest(&repo, &trace_file).success();

    fs::write(&source, format!("fn {symbol}() {{ }}\n")).expect("change source");
    rhumbly(&["index"], &repo).assert().success();
    fs::write(&trace_file, trace("02", symbol, 10)).expect("write older trace");
    ingest(&repo, &trace_file).success();

    let listed = rhumbly(&["traces", "list", "--format", "json"], &repo)
        .output()
        .expect("list traces");
    let report: Value = serde_json::from_slice(&listed.stdout).expect("parse trace report");
    let rows = report["observations"]
        .as_array()
        .expect("observation rows")
        .iter()
        .map(|row| (row["span_id"].as_str(), row["stale"].as_bool()))
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [(Some("01"), Some(true)), (Some("02"), Some(false))],
        "{report}"
    );
    assert!(
        report["observations"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(|row| row["span_name"] == symbol)),
        "{report}"
    );
}
