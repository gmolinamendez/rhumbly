#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use assert_cmd::Command;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir_in};

fn secure_dir() -> TempDir {
    let parent = std::env::var_os("RHUMBLY_TEST_SECURE_TOOL_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .or_else(|| std::env::var_os("USERPROFILE"))
        .expect("set RHUMBLY_TEST_SECURE_TOOL_DIR, HOME or USERPROFILE to a trusted directory");
    tempdir_in(parent).expect("create trusted MCP diff fixture")
}

fn rhumbly(repo: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.arg("--repo").arg(repo);
    command
}

#[test]
fn mcp_diff_is_advertised_and_matches_cli_output() {
    let directory = secure_dir();
    let repo = directory.path();
    let source = repo.join("main.rs");
    fs::write(&source, "fn before() {}\n").expect("write initial source");
    rhumbly(repo).arg("index").assert().success();
    fs::write(&source, "fn after() {}\n").expect("write changed source");
    rhumbly(repo).arg("index").assert().success();

    let input = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "diff", "arguments": {}}}),
    ]
    .iter()
    .map(|request| format!("{request}\n"))
    .collect::<String>();
    let output = rhumbly(repo)
        .arg("mcp")
        .write_stdin(input)
        .assert()
        .success();
    let responses = String::from_utf8(output.get_output().stdout.clone())
        .expect("MCP output is UTF-8")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("MCP response is JSON"))
        .collect::<Vec<_>>();
    let tools = responses[0]["result"]["tools"]
        .as_array()
        .expect("MCP tool list");
    assert!(tools.iter().any(|tool| tool["name"] == "diff"));
    let response = &responses[1];
    assert_eq!(response["result"]["isError"], false);
    let mcp: Value = serde_json::from_str(
        response["result"]["content"][0]["text"]
            .as_str()
            .expect("diff text"),
    )
    .expect("diff result");
    let cli = rhumbly(repo)
        .args(["--format", "json", "diff"])
        .assert()
        .success();
    let cli: Value = serde_json::from_slice(&cli.get_output().stdout).expect("CLI diff");
    assert_eq!(mcp, cli);
    assert_eq!(mcp["schema"], "rhumbly.diff.v1");
    assert_eq!(mcp["status"], "available");
}
