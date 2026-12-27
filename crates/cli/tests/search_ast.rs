#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const QUERY: &str = "(function_item name: (identifier) @name)";

fn rhumbly(repo: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.arg("--repo").arg(repo);
    command
}

fn indexed_repo() -> TempDir {
    let repo = tempdir().expect("create workspace");
    for (path, name) in [("z.rs", "second"), ("a.rs", "first")] {
        fs::write(repo.path().join(path), format!("fn {name}() {{}}\n")).expect("write fixture");
    }
    rhumbly(repo.path()).arg("index").assert().success();
    repo
}

fn search(repo: &Path, format: &str) -> Vec<u8> {
    rhumbly(repo)
        .args([
            "search",
            QUERY,
            "--mode",
            "ast",
            "--language",
            "rust",
            "--format",
            format,
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone()
}

#[test]
fn ast_search_formats_preserve_deterministic_path_order() {
    let repo = indexed_repo();
    for format in ["compact", "json", "jsonl"] {
        let stdout = search(repo.path(), format);
        assert_eq!(stdout, search(repo.path(), format));
        if format == "compact" {
            let stdout = String::from_utf8(stdout).expect("utf-8");
            assert!(stdout.starts_with("a.rs:1:4: fn first() {}\nz.rs:1:4: fn second() {}\n"));
        } else {
            if format == "jsonl" {
                assert_eq!(stdout.iter().filter(|byte| **byte == b'\n').count(), 1);
            }
            let report: Value = serde_json::from_slice(&stdout).expect("search envelope");
            assert_eq!(report["query"]["mode"], "ast");
            assert_eq!(report["results"][0]["path"], "a.rs");
            assert_eq!(report["results"][1]["path"], "z.rs");
        }
    }
}

#[test]
fn mcp_ast_search_uses_the_same_scope_and_results_as_cli() {
    let repo = indexed_repo();
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
    "params": {"name": "search", "arguments": {
        "pattern": QUERY, "mode": "ast", "language": "rust", "path": "z*.rs"
    }}});
    let rpc = rhumbly(repo.path())
        .arg("mcp")
        .write_stdin(format!("{request}\n"))
        .assert()
        .success();
    let response: Value = serde_json::from_slice(&rpc.get_output().stdout).expect("MCP response");
    assert_eq!(response["result"]["isError"], false, "{response}");
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("tool result");
    let report: Value = serde_json::from_str(text).expect("search envelope");
    assert_eq!(report["results"].as_array().expect("results").len(), 1);
    assert_eq!(report["results"][0]["path"], "z.rs");
    assert_eq!(report["query"]["language"], "rust");
    assert_eq!(report["query"]["path"], "z*.rs");

    let cli = rhumbly(repo.path())
        .args([
            "search",
            QUERY,
            "--mode",
            "ast",
            "--language",
            "rust",
            "--path",
            "z*.rs",
            "--format",
            "jsonl",
        ])
        .assert()
        .success();
    let cli_report: Value =
        serde_json::from_slice(&cli.get_output().stdout).expect("CLI search envelope");
    assert_eq!(report, cli_report);
}

#[test]
fn invalid_ast_query_exits_with_a_diagnostic_and_no_results() {
    let repo = indexed_repo();
    rhumbly(repo.path())
        .args([
            "search",
            "(function_item",
            "--mode",
            "ast",
            "--language",
            "rust",
        ])
        .assert()
        .code(1)
        .stdout("")
        .stderr(predicates::str::contains("invalid Tree-sitter query"));
}

#[test]
fn cli_ast_search_applies_limit_budget_and_strict_flags() {
    let repo = indexed_repo();
    let command = || {
        let mut command = rhumbly(repo.path());
        command.args([
            "search",
            QUERY,
            "--mode",
            "ast",
            "--language",
            "rust",
            "--format",
            "json",
        ]);
        command
    };
    for (option, reason, count) in [("--limit=1", "limit", 1), ("--budget=1", "budget", 0)] {
        let output = command().arg(option).assert().success();
        let report: Value = serde_json::from_slice(&output.get_output().stdout).expect("report");
        assert_eq!(report["results"].as_array().expect("results").len(), count);
        assert_eq!(report["truncation"]["reason"], reason);
    }

    fs::write(repo.path().join("a.rs"), "fn changed() {}\n").expect("change indexed source");
    command()
        .arg("--strict")
        .assert()
        .code(1)
        .stdout("")
        .stderr(predicates::str::contains("index is stale for 1 files"));
}
