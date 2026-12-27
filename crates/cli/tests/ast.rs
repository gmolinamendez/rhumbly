#![allow(clippy::expect_used)]

use assert_cmd::Command;
use serde_json::Value;

#[test]
fn ast_returns_grounded_nodes_within_budget() {
    let repo = tempfile::tempdir().expect("workspace");
    let source = "fn fixture() { println!(\"hello\"); }\n";
    std::fs::write(repo.path().join("fixture.rs"), source).expect("source file");
    for format in ["json", "jsonl", "compact"] {
        let result = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
            .current_dir(repo.path())
            .args(["--format", format, "ast", "fixture.rs", "--budget", "1800"])
            .assert()
            .success();
        let bytes = &result.get_output().stdout;
        assert!(bytes.len() <= 1800);
        let report: Value = serde_json::from_slice(bytes).expect("AST report");
        assert_eq!(report["schema"], "rhumbly.ast.v1");
        assert!(
            report["nodes"]
                .as_array()
                .expect("AST nodes")
                .iter()
                .any(|node| {
                    node["kind"] == "identifier"
                        && node["field"] == "name"
                        && node["start_byte"] == 3
                        && node["end_byte"] == 10
                })
        );
    }
}

#[test]
fn ast_rejects_escaping_paths_and_budgets_below_metadata() {
    let repo = tempfile::tempdir().expect("workspace");
    std::fs::write(repo.path().join("fixture.rs"), "fn fixture() {}").expect("fixture");
    for args in [
        ["ast", "../fixture.rs", "--budget", "1200"],
        ["ast", "fixture.rs", "--budget", "1"],
    ] {
        Command::new(env!("CARGO_BIN_EXE_rhumbly"))
            .current_dir(repo.path())
            .args(args)
            .assert()
            .failure()
            .stdout("");
    }
}

#[test]
fn mcp_ast_runs_the_same_syntax_inspection() {
    let repo = tempfile::tempdir().expect("workspace");
    std::fs::write(repo.path().join("fixture.rs"), "fn fixture() {}").expect("fixture");
    let request = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ast","arguments":{"path":"fixture.rs","byte_offset":3,"depth":4,"budget":1200}}}"#;
    let result = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .current_dir(repo.path())
        .arg("mcp")
        .write_stdin(format!("{request}\n"))
        .assert()
        .success();
    let response: Value = serde_json::from_slice(&result.get_output().stdout).expect("MCP result");
    assert_eq!(response["result"]["isError"], false, "{response}");
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("tool text");
    let result: Value = serde_json::from_str(text).expect("AST JSON");
    assert_eq!(result["schema"], "rhumbly.ast.v1");
}
