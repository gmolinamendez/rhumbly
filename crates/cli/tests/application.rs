#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

fn rhumbly(repo: &Path) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    process.arg("--repo").arg(repo);
    process
}

fn indexed_repo() -> TempDir {
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join("Dockerfile"), "FROM alpine\nEXPOSE 80\n")
        .expect("write Dockerfile");
    rhumbly(repo.path()).arg("index").assert().success();
    repo
}

fn json_report(repo: &Path, format: &str) -> Value {
    let output = rhumbly(repo)
        .args(["app", "--format", format, "--category", "container_image"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    let stdout = &output.get_output().stdout;
    if format == "jsonl" {
        assert_eq!(stdout.split_inclusive(|byte| *byte == b'\n').count(), 1);
    }
    serde_json::from_slice(stdout).expect("parse application envelope")
}

#[test]
fn app_emits_versioned_json_jsonl_and_readable_compact_output() {
    let repo = indexed_repo();
    let report = json_report(repo.path(), "json");
    assert_eq!(report["schema"], "rhumbly.app.v1");
    assert_eq!(report["freshness"], "fresh");
    assert_eq!(report["facts"][0]["name"], "alpine");
    assert_eq!(report["facts"][0]["path"], "Dockerfile");
    assert_eq!(report["facts"][0]["certainty"], "explicit");
    assert_eq!(report["facts"].as_array().expect("facts").len(), 1);
    assert_eq!(json_report(repo.path(), "jsonl"), report);
    rhumbly(repo.path())
        .args(["app", "alpine", "--format", "compact"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Dockerfile").and(predicate::str::contains("alpine")));
}

#[test]
fn app_strict_exits_nonzero_without_emitting_stale_facts() {
    let repo = indexed_repo();
    fs::write(repo.path().join("Dockerfile"), "FROM ubuntu\n").expect("change source");
    rhumbly(repo.path())
        .args(["app", "--strict"])
        .assert()
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("stale"));
}

#[test]
fn mcp_app_advertises_tool_and_matches_cli_json() {
    let repo = indexed_repo();
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"app","arguments":{"category":"container_image"}}}),
    ];
    let input: String = requests
        .iter()
        .map(|request| format!("{request}\n"))
        .collect();
    let output = rhumbly(repo.path())
        .arg("mcp")
        .write_stdin(input)
        .assert()
        .success();
    let stdout = std::str::from_utf8(&output.get_output().stdout).expect("UTF-8");
    let mut messages = stdout
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("JSON-RPC"));
    let listing = messages.next().expect("tool listing");
    assert!(
        listing["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .any(|tool| tool["name"] == "app")
    );
    let response = messages.next().expect("tool response");
    assert_eq!(response["result"]["isError"], false, "{response}");
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("text content");
    let payload: Value = serde_json::from_str(text).expect("application envelope");
    assert_eq!(payload, json_report(repo.path(), "json"));
}

#[test]
fn app_compact_only_prints_adapter_notes_with_describe() {
    let repo = indexed_repo();
    let compact = rhumbly(repo.path())
        .args(["app", "alpine", "--format", "compact"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&compact.get_output().stdout);
    assert_eq!(stdout.lines().count(), 4, "{stdout}");
    assert!(!stdout.contains("Unsupported:"), "{stdout}");
    assert!(stdout.contains("Dockerfile\n  alpine : 1"), "{stdout}");
    rhumbly(repo.path())
        .args(["app", "alpine", "--format", "compact", "--describe"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Unsupported:"));
    let report = json_report(repo.path(), "json");
    for key in ["adapters", "unsupported"] {
        assert!(!report[key].as_array().expect(key).is_empty());
    }
}
