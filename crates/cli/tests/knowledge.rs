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
    fs::write(
        repo.path().join("README.md"),
        "# Cache policy\nUse `refresh_cache`.\n",
    )
    .expect("write fixture");
    fs::write(repo.path().join("lib.rs"), "pub fn refresh_cache() {}\n").expect("write source");
    rhumbly(repo.path()).arg("index").assert().success();
    repo
}

#[test]
fn knowledge_formats_return_the_same_grounded_result() {
    let repo = indexed_repo();
    rhumbly(repo.path())
        .args(["knowledge", "Cache policy"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Cache policy"));

    let run = |format| {
        let output = rhumbly(repo.path())
            .args(["knowledge", "--format", format, "Cache policy"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(output).expect("utf-8")
    };
    let json = run("json");
    let jsonl = run("jsonl");
    assert_eq!(jsonl.lines().count(), 1);
    let report: Value = serde_json::from_str(&json).expect("parse JSON");
    assert_eq!(
        report,
        serde_json::from_str::<Value>(&jsonl).expect("parse JSONL")
    );
    assert_eq!(report["schema"], "rhumbly.knowledge.v1");
    assert_eq!(report["results"][0]["qualified_name"], "Cache policy");
    assert_eq!(report["results"][0]["path"], "README.md");
}

#[test]
fn strict_knowledge_refuses_edited_source() {
    let repo = indexed_repo();
    fs::write(repo.path().join("README.md"), "# Edited policy\n").expect("edit");
    rhumbly(repo.path())
        .args(["knowledge", "--strict"])
        .assert()
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("stale"));
}

#[test]
fn mcp_knowledge_lists_optional_query_and_matches_cli_json() {
    let repo = indexed_repo();
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
        "name":"knowledge","arguments":{"citations":true}
    }});
    let output = rhumbly(repo.path())
        .arg("mcp")
        .write_stdin(format!("{list}\n{call}\n"))
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let output = String::from_utf8(output).expect("utf-8");
    let mut responses = output
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("JSON-RPC"));
    let list = responses.next().expect("tool list");
    let tool = list["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == "knowledge")
        .expect("knowledge tool");
    assert_eq!(tool["inputSchema"]["properties"]["query"]["type"], "string");
    assert_eq!(tool["inputSchema"]["required"], json!([]));

    let response = responses.next().expect("tool response");
    let actual = response["result"]["content"][0]["text"]
        .as_str()
        .expect("tool JSON");
    let expected = rhumbly(repo.path())
        .args(["knowledge", "--citations", "--format", "jsonl"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(actual.trim_end().lines().count(), 1);
    assert_eq!(actual.as_bytes(), expected);
}

#[test]
fn knowledge_rejects_traversal_and_reports_an_unpublished_revision() {
    let repo = indexed_repo();
    rhumbly(repo.path())
        .args(["knowledge", "--path", "../outside"])
        .assert()
        .failure()
        .stdout(predicate::str::is_empty());

    let revision = "a".repeat(40);
    let output = rhumbly(repo.path())
        .args(["knowledge", "--rev", &revision, "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let report: Value = serde_json::from_slice(&output).expect("parse JSON");
    assert_eq!(report["freshness"], "unavailable");
    assert_eq!(report["results"], json!([]));
}
