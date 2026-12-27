#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use assert_cmd::Command;

#[test]
fn workspace_sweep_accepts_no_language_and_enforces_output_budget() {
    let workspace = tempfile::tempdir().expect("workspace");
    for format in ["compact", "json", "jsonl"] {
        let result = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
            .arg("--repo")
            .arg(workspace.path())
            .args([
                "--format",
                format,
                "diagnostics",
                "--workspace",
                "--trust-lsp",
                "--budget",
                "512",
            ])
            .assert()
            .success();
        let bytes = &result.get_output().stdout;
        assert!(bytes.len() <= 512);
        if format != "compact" {
            let value: serde_json::Value = serde_json::from_slice(bytes).expect("workspace report");
            assert_eq!(value["schema"], "rhumbly.workspace-diagnostics.v1");
            assert_eq!(value["files"], serde_json::json!({}));
            assert_eq!(value["truncated"], false);
        }
    }
}

#[test]
fn mcp_workspace_pull_still_requires_language_or_path() {
    let workspace = tempfile::tempdir().expect("workspace");
    let result = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .arg("--repo")
        .arg(workspace.path())
        .args(["mcp", "--trust-lsp"])
        .write_stdin(concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"diagnostics\",\"arguments\":{\"workspace\":true,\"trust_lsp\":true}}}\n"
        ))
        .assert()
        .success();
    let stdout = std::str::from_utf8(&result.get_output().stdout).expect("MCP JSON");
    let reply: serde_json::Value =
        serde_json::from_str(stdout.lines().last().expect("MCP reply")).expect("MCP JSON");
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    assert!(
        reply.to_string().contains("supply --path or --language"),
        "{reply}"
    );
}
