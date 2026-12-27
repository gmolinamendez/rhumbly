#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use serde_json::{Value, json};
use tempfile::tempdir;

fn rhumbly(repo: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.arg("--repo").arg(repo);
    command
}

#[test]
fn workspace_is_available_before_indexing_in_all_transports() {
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join("composer.json"), "{}").expect("write manifest");

    let result = rhumbly(repo.path())
        .args(["--format", "json", "workspace"])
        .assert()
        .success();
    let report: Value = serde_json::from_slice(&result.get_output().stdout).expect("JSON report");
    assert_eq!(report["schema"], "rhumbly.workspace.v1");
    assert_eq!(report["manifests"][0]["path"], "composer.json");

    let result = rhumbly(repo.path())
        .args(["--format", "jsonl", "workspace"])
        .assert()
        .success();
    let output = std::str::from_utf8(&result.get_output().stdout).expect("UTF-8");
    assert_eq!(output.lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(output).expect("JSONL report"),
        report
    );

    let compact = rhumbly(repo.path()).arg("workspace").assert().success();
    let output = std::str::from_utf8(&compact.get_output().stdout).expect("UTF-8");
    assert!(output.contains("composer.json"));

    for format in ["compact", "json", "jsonl"] {
        let arguments = ["--format", format, "workspace"];
        let first = rhumbly(repo.path()).args(arguments).assert().success();
        let second = rhumbly(repo.path()).args(arguments).assert().success();
        assert_eq!(
            first.get_output().stdout,
            second.get_output().stdout,
            "{format} output"
        );
    }

    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "workspace", "arguments": {}}}),
    ];
    let input: String = requests
        .iter()
        .map(|request| format!("{request}\n"))
        .collect();
    let result = rhumbly(repo.path())
        .arg("mcp")
        .write_stdin(input)
        .assert()
        .success();
    let output = std::str::from_utf8(&result.get_output().stdout).expect("UTF-8");
    let responses: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC response"))
        .collect();
    let list = responses
        .iter()
        .find(|value| value["id"] == 2)
        .expect("tool list");
    assert!(
        list["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .any(|tool| tool["name"] == "workspace")
    );
    let call = responses
        .iter()
        .find(|value| value["id"] == 3)
        .expect("tool response");
    assert_eq!(call["result"]["isError"], false);
    let text = call["result"]["content"][0]["text"]
        .as_str()
        .expect("text content");
    assert_eq!(
        serde_json::from_str::<Value>(text).expect("MCP report"),
        report
    );
    assert!(!repo.path().join(".rhumbly").exists());
}
