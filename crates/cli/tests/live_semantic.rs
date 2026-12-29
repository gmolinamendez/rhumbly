#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

#[path = "live_semantic_mock/changed_cases.rs"]
mod changed_cases;
#[path = "live_semantic_mock/likely_false_cases.rs"]
mod likely_false_cases;
mod live_semantic_mock;
#[path = "live_semantic_mock/preview_cases.rs"]
mod preview_cases;
#[path = "live_semantic_mock/trust_cases.rs"]
mod trust_cases;

use std::{env, fs, path::Path};

use assert_cmd::Command;
use rhumbly_daemon::{DaemonConfig, DaemonServer};
use serde_json::{Value, json};
use std::path::PathBuf;
use tempfile::tempdir;

fn rhumbly(repo: &Path) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    process.arg("--repo").arg(repo);
    process
}

fn server() -> String {
    env::current_exe()
        .expect("test executable")
        .into_os_string()
        .into_string()
        .expect("UTF-8 executable path")
}

fn common_args<'a>(command: &'a mut Command, mode: &str) -> &'a mut Command {
    command.args([
        "--path",
        "lib.rs",
        "--server",
        &server(),
        "--server-arg=--rhumbly-mock-lsp",
        "--server-arg",
        mode,
    ])
}

fn cli(repo: &Path, format: &str, command: &[&str], mode: &str) -> String {
    let result = common_args(rhumbly(repo).args(["--format", format]).args(command), mode)
        .arg("--trust-lsp")
        .assert()
        .success();
    String::from_utf8(result.get_output().stdout.clone()).expect("UTF-8 output")
}

fn mcp(repo: &Path, flags: &[&str], tool: &str, arguments: Value) -> Value {
    mcp_session(repo, flags, [(2, tool, arguments)])
        .into_iter()
        .find(|response| response["id"] == 2)
        .expect("tool response")
}

fn mcp_session<'a>(
    repo: &Path,
    flags: &[&str],
    calls: impl IntoIterator<Item = (u32, &'a str, Value)>,
) -> Vec<Value> {
    mcp_session_with(rhumbly(repo), flags, calls)
}

fn mcp_session_with<'a>(
    mut command: Command,
    flags: &[&str],
    calls: impl IntoIterator<Item = (u32, &'a str, Value)>,
) -> Vec<Value> {
    let handshake = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    ];
    let input: String = handshake
        .into_iter()
        .chain(calls.into_iter().map(|(id, tool, arguments)| {
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
                "params":{"name":tool,"arguments":arguments}})
        }))
        .map(|request| format!("{request}\n"))
        .collect();
    let result = command
        .arg("mcp")
        .args(flags)
        .timeout(std::time::Duration::from_secs(20))
        .write_stdin(input)
        .assert()
        .success();
    std::str::from_utf8(&result.get_output().stdout)
        .expect("UTF-8 MCP")
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC response"))
        .collect()
}

const LIVE_OVERRIDE_FLAGS: &[&str] = &["--trust-lsp", "--allow-lsp-server-override"];

fn assert_parity(repo: &Path, tool: &str, arguments: Value, expected: &str) {
    let reply = mcp(repo, LIVE_OVERRIDE_FLAGS, tool, arguments);
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let actual_text = reply["result"]["content"][0]["text"]
        .as_str()
        .expect("MCP text");
    assert_eq!(actual_text.trim_end().lines().count(), 1);
    let actual_val: Value = serde_json::from_str(actual_text).expect("parse MCP JSON");
    let expected_val: Value = serde_json::from_str(expected).expect("parse expected JSON");
    assert_eq!(actual_val, expected_val);
}

fn trust_gate_refuses_without_starting_a_server(repo: &Path) {
    for command in [&["diagnostics"][..], &["semantic", "symbols"]] {
        common_args(rhumbly(repo).args(command), "marker")
            .assert()
            .failure()
            .stderr(predicates::str::contains("--trust-lsp"));
    }
    for (tool, operation) in [("semantic", "symbols"), ("diagnostics", "")] {
        for trust in [None, Some(false)] {
            let mut args = json!({"path":"lib.rs","server":server(),
                "server_args":["--rhumbly-mock-lsp","marker"]});
            if !operation.is_empty() {
                args["operation"] = json!(operation);
            }
            if let Some(trust) = trust {
                args["trust_lsp"] = json!(trust);
            }
            let result = mcp(repo, LIVE_OVERRIDE_FLAGS, tool, args);
            assert!(
                result["error"].is_object() || result["result"]["isError"] == true,
                "{result}"
            );
            assert!(result.to_string().contains("trust"), "{result}");
        }
    }
    assert!(!repo.join("started").exists());
}

fn mcp_requires_process_approval_for_live_server_overrides(repo: &Path) {
    for (tool, schema) in [
        ("semantic", "rhumbly.semantic.v1"),
        ("diagnostics", "rhumbly.diagnostics.v1"),
    ] {
        let mut args = json!({"path":"lib.rs","trust_lsp":true,"server":server(),
            "server_args":["--rhumbly-mock-lsp","marker"]});
        if tool == "semantic" {
            args["operation"] = json!("symbols");
        }
        for (flags, required_flag) in [
            (&[][..], "--trust-lsp"),
            (&["--trust-lsp"][..], "--allow-lsp-server-override"),
        ] {
            let reply = mcp(repo, flags, tool, args.clone());
            assert!(
                reply["error"].is_object() || reply["result"]["isError"] == true,
                "{reply}"
            );
            assert!(reply.to_string().contains(required_flag), "{reply}");
            assert!(!repo.join("started").exists());
        }

        args["server_args"][1] = json!("normal");
        let reply = mcp(repo, LIVE_OVERRIDE_FLAGS, tool, args);
        assert_eq!(reply["result"]["isError"], false, "{reply}");
        let report: Value = serde_json::from_str(
            reply["result"]["content"][0]["text"]
                .as_str()
                .expect("report text"),
        )
        .expect("JSON report");
        assert_eq!(report["schema"], schema);
    }
}

fn semantic_formats_and_invalid_coordinate(repo: &Path) {
    let command = &["semantic", "hover", "--byte-offset", "4"];
    let jsonl = cli(repo, "jsonl", command, "normal");
    assert_eq!(jsonl.lines().count(), 1);
    let report: Value = serde_json::from_str(&jsonl).expect("semantic JSONL report");
    assert_eq!(report["hover"]["text"], "type Needle");
    assert!(cli(repo, "compact", command, "normal").contains("type Needle"));

    common_args(
        rhumbly(repo).args(["semantic", "hover", "--line", "1", "--col", "99"]),
        "marker",
    )
    .arg("--trust-lsp")
    .assert()
    .failure();
    assert!(!repo.join("started").exists());
}

fn navigation_matches_mcp_and_preserves_certainty(repo: &Path) {
    for operation in [
        "definition",
        "references",
        "implementation",
        "type-definition",
        "hover",
        "symbols",
    ] {
        let mut command = vec!["semantic", operation];
        let mut args = json!({"operation":operation,"path":"lib.rs","trust_lsp":true,
            "server":server(),"server_args":["--rhumbly-mock-lsp","normal"]});
        if operation != "symbols" {
            command.extend(["--line", "1", "--col", "2"]);
            args["byte_offset"] = json!(4);
        }
        if operation == "references" {
            command.push("--include-declaration");
            args["include_declaration"] = json!(true);
        }
        let output = cli(repo, "json", &command, "normal");
        let report: Value = serde_json::from_str(&output).expect("semantic report");
        assert_eq!(report["schema"], "rhumbly.semantic.v1");
        match operation {
            "hover" => assert_eq!(report["hover"]["text"], "type Needle"),
            "symbols" => assert_eq!(report["symbols"][0]["name"], "Needle"),
            _ => {
                assert_eq!(report["locations"][0]["path"], "lib.rs");
                if operation == "implementation" {
                    assert_eq!(report["locations"][0]["certainty"], "candidate");
                }
                if operation == "type-definition" {
                    assert_eq!(report["locations"][0]["certainty"], "verified_static");
                }
            }
        }
        assert_parity(repo, "semantic", args, &output);
    }
}

fn diagnostics_pull_and_push_match_mcp_and_render_in_all_formats(repo: &Path) {
    let command = &["diagnostics", "--severity", "warning", "--limit", "1"];
    for mode in ["normal", "push"] {
        let output = cli(repo, "json", command, mode);
        let report: Value = serde_json::from_str(&output).expect("diagnostics report");
        assert_eq!(report["schema"], "rhumbly.diagnostics.v1");
        assert_eq!(
            report["diagnostics"].as_array().expect("diagnostics").len(),
            1
        );
        let diagnostic = &report["diagnostics"][0];
        assert_eq!(diagnostic["severity"], "warning");
        assert_eq!(diagnostic["message"], "mock warning");
        assert_eq!(diagnostic["certainty"], "verified_static");
        assert_eq!(diagnostic["column"], 2);
        assert_eq!(diagnostic["line"], 1);
        assert_eq!(diagnostic["byte_range"], json!({"start":4,"end":10}));

        let jsonl = cli(repo, "jsonl", command, mode);
        assert_eq!(jsonl.lines().count(), 1);
        assert_eq!(
            serde_json::from_str::<Value>(&jsonl).expect("JSONL report"),
            report
        );
        let compact = cli(repo, "compact", command, mode);
        assert!(
            compact.contains("lib.rs:1:2 [warning] (W001): mock warning"),
            "{compact}"
        );
        assert_parity(
            repo,
            "diagnostics",
            json!({"path":"lib.rs","trust_lsp":true,
            "severity":"warning","limit":1,"server":server(),"server_args":["--rhumbly-mock-lsp",mode]}),
            &output,
        );
    }
}

fn oneshot_limit_sets_truncated_flag(repo: &Path) {
    let output = cli(repo, "json", &["diagnostics", "--limit", "1"], "normal");
    let report: Value = serde_json::from_str(&output).expect("diagnostics report");
    assert_eq!(
        report["diagnostics"].as_array().expect("diagnostics").len(),
        1
    );
    assert_eq!(report["truncated"], true);

    let compact = cli(repo, "compact", &["diagnostics", "--limit", "1"], "normal");
    assert_eq!(compact.lines().last(), Some("truncated"), "{compact}");
}

fn unsupported_method_is_successful_in_cli_and_mcp() {
    let workspace = tempdir().expect("create workspace");
    let repo = workspace.path();
    fs::write(repo.join("lib.rs"), "😀needle\r\n").expect("write fixture");
    let output = cli(
        repo,
        "json",
        &["semantic", "hover", "--byte-offset", "4"],
        "m3_unsupported",
    );
    let report: Value = serde_json::from_str(&output).expect("semantic report");
    assert_eq!(report["reason"], "unsupported_method");
    assert_eq!(report.get("hover"), Some(&Value::Null));
    assert_parity(
        repo,
        "semantic",
        json!({
            "operation": "hover",
            "path": "lib.rs",
            "byte_offset": 4,
            "trust_lsp": true,
            "server": server(),
            "server_args": ["--rhumbly-mock-lsp", "m3_unsupported"]
        }),
        &output,
    );
}

fn main() {
    if trust_cases::serve_preset() {
        return;
    }
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("--rhumbly-mock-lsp") => {
            live_semantic_mock::serve(&args.next().expect("mock mode"));
            return;
        }
        Some("live_trust") => {
            trust_cases::run(&args.next().expect("trust case"));
            return;
        }
        Some("unused_import_fallback") => {
            preview_cases::unused_import_fallback();
            return;
        }
        Some("likely_false") => {
            likely_false_cases::run();
            return;
        }
        Some("changed_diagnostics") => {
            changed_cases::run();
            return;
        }
        Some("m3_unsupported") => {
            unsupported_method_is_successful_in_cli_and_mcp();
            return;
        }
        Some("edit_previews_and_settings_reload") => {
            preview_cases::run();
            likely_false_cases::run();
            println!("LSP edit preview and settings reload tests passed");
            return;
        }
        Some("mcp_reuses_trusted_lsp_and_shuts_it_down_on_eof") => {
            mcp_reuses_trusted_lsp_and_shuts_it_down_on_eof();
            println!("MCP warm LSP integration test passed");
            return;
        }
        _ => {}
    }
    for case in trust_cases::CASES {
        trust_cases::run(case);
    }
    preview_cases::unused_import_fallback();
    preview_cases::run();
    likely_false_cases::run();
    changed_cases::run();
    mcp_reuses_trusted_lsp_and_shuts_it_down_on_eof();
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join("lib.rs"), "😀needle\r\n").expect("write fixture");
    unsupported_method_is_successful_in_cli_and_mcp();
    mcp_requires_process_approval_for_live_server_overrides(repo.path());
    trust_gate_refuses_without_starting_a_server(repo.path());
    navigation_matches_mcp_and_preserves_certainty(repo.path());
    semantic_formats_and_invalid_coordinate(repo.path());
    diagnostics_pull_and_push_match_mcp_and_render_in_all_formats(repo.path());
    oneshot_limit_sets_truncated_flag(repo.path());
    ide_ops_and_workspace_diagnostics_match_mcp(repo.path());
    symbol_shortcut_resolves_unique_and_reports_ambiguous();
    external_targets_gated_on_mcp_and_daemon();
    daemon_routing_and_one_shot_fallback();
}

fn mcp_reuses_trusted_lsp_and_shuts_it_down_on_eof() {
    let workspace = tempdir().expect("create MCP workspace");
    let repo = workspace.path();
    fs::write(repo.join("lib.rs"), "😀needle\r\n").expect("write fixture");
    fs::create_dir(repo.join(".rhumbly")).expect("create config directory");
    fs::write(
        repo.join(".rhumbly/config.toml"),
        "[lsp.settings.rust.rust-analyzer.check]\ncommand = \"clippy\"\n",
    )
    .expect("configure LSP");
    let diagnostics = json!({"path":"lib.rs","trust_lsp":true,"server":server(),
        "server_args":["--rhumbly-mock-lsp","mcp_warm"]});
    let mut semantic = diagnostics.clone();
    semantic["operation"] = json!("symbols");
    let replies = mcp_session(
        repo,
        LIVE_OVERRIDE_FLAGS,
        [(2, "semantic", semantic), (3, "diagnostics", diagnostics)],
    );
    for id in [2, 3] {
        let reply = replies
            .iter()
            .find(|reply| reply["id"] == id)
            .expect("tool response");
        assert_eq!(reply["result"]["isError"], false, "{reply}");
    }

    let events = fs::read_to_string(repo.join("lsp_events")).expect("LSP events");
    let (pid, _) = events.split_once(' ').expect("mock process ID");
    assert_eq!(
        events.lines().collect::<Vec<_>>(),
        [
            "initialize",
            "textDocument/documentSymbol",
            "textDocument/diagnostic",
            "shutdown",
            "exit"
        ]
        .map(|method| format!("{pid} {method}")),
    );
    #[cfg(unix)]
    {
        let process = std::process::Command::new("kill")
            .args(["-0", pid])
            .env("LC_ALL", "C")
            .output()
            .expect("check LSP process");
        let stderr = String::from_utf8_lossy(&process.stderr);
        assert!(
            !process.status.success() && stderr.contains("No such process"),
            "LSP child {pid} was not confirmed reaped: {stderr}"
        );
    }
    let configuration: Value = serde_json::from_slice(
        &fs::read(repo.join("configuration.json")).expect("workspace configuration response"),
    )
    .expect("JSON configuration");
    assert_eq!(
        configuration,
        json!([
            {"command": "clippy"}, null, {"rust-analyzer": {"check": {"command": "clippy"}}}
        ])
    );
}

fn ide_ops_and_workspace_diagnostics_match_mcp(repo: &Path) {
    // 1. call-hierarchy
    let ch_out = cli(
        repo,
        "json",
        &[
            "semantic",
            "call-hierarchy",
            "--byte-offset",
            "4",
            "--direction",
            "both",
        ],
        "normal",
    );
    let ch_val: Value = serde_json::from_str(&ch_out).expect("ch json");
    assert_eq!(ch_val["incoming"][0]["item"]["name"], "caller");
    assert_eq!(ch_val["certainty"], "inferred");
    assert_parity(
        repo,
        "semantic",
        json!({
            "operation": "call-hierarchy",
            "path": "lib.rs",
            "byte_offset": 4,
            "direction": "both",
            "trust_lsp": true,
            "server": server(),
            "server_args": ["--rhumbly-mock-lsp", "normal"]
        }),
        &ch_out,
    );

    // 2. type-hierarchy (subtypes always candidate)
    let th_out = cli(
        repo,
        "json",
        &[
            "semantic",
            "type-hierarchy",
            "--byte-offset",
            "4",
            "--direction",
            "both",
        ],
        "normal",
    );
    let th_val: Value = serde_json::from_str(&th_out).expect("th json");
    assert_eq!(th_val["supertypes"][0]["name"], "Base");
    assert_eq!(th_val["subtypes"][0]["name"], "SubNeedle");
    assert_eq!(th_val["subtypes"][0]["certainty"], "candidate");
    assert_eq!(th_val["certainty"], "candidate");
    assert_parity(
        repo,
        "semantic",
        json!({
            "operation": "type-hierarchy",
            "path": "lib.rs",
            "byte_offset": 4,
            "direction": "both",
            "trust_lsp": true,
            "server": server(),
            "server_args": ["--rhumbly-mock-lsp", "normal"]
        }),
        &th_out,
    );

    // 3. workspace-symbols using --language rust (no --path!)
    let ws_res = rhumbly(repo)
        .args([
            "--format",
            "json",
            "semantic",
            "workspace-symbols",
            "--language",
            "rust",
            "--query",
            "Needle",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "normal",
        ])
        .assert()
        .success();
    let ws_out = String::from_utf8(ws_res.get_output().stdout.clone()).expect("utf8");
    let ws_val: Value = serde_json::from_str(&ws_out).expect("ws json");
    assert_eq!(ws_val["symbols"][0]["name"], "Needle");
    assert_parity(
        repo,
        "semantic",
        json!({
            "operation": "workspace-symbols",
            "language": "rust",
            "query": "Needle",
            "trust_lsp": true,
            "server": server(),
            "server_args": ["--rhumbly-mock-lsp", "normal"]
        }),
        &ws_out,
    );

    // 4. diagnostics --workspace (supported + -32601 fallback)
    let wd_res = rhumbly(repo)
        .args([
            "--format",
            "json",
            "diagnostics",
            "--workspace",
            "--language",
            "rust",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "normal",
        ])
        .assert()
        .success();
    let wd_out = String::from_utf8(wd_res.get_output().stdout.clone()).expect("utf8");
    let wd_val: Value = serde_json::from_str(&wd_out).expect("wd json");
    assert_eq!(wd_val["source"], "pull");
    assert_eq!(wd_val["diagnostics"].as_array().expect("arr").len(), 2);
    assert_parity(
        repo,
        "diagnostics",
        json!({
            "workspace": true,
            "language": "rust",
            "trust_lsp": true,
            "server": server(),
            "server_args": ["--rhumbly-mock-lsp", "normal"]
        }),
        &wd_out,
    );

    let unsup_res = rhumbly(repo)
        .args([
            "--format",
            "json",
            "diagnostics",
            "--workspace",
            "--language",
            "rust",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "ws_unsupported",
        ])
        .assert()
        .success();
    let unsup_val: Value =
        serde_json::from_slice(&unsup_res.get_output().stdout).expect("unsup json");
    assert!(unsup_val["source"].is_null());
    assert_eq!(unsup_val["unsupported"], true);
    assert_eq!(unsup_val["diagnostics"].as_array().expect("arr").len(), 0);

    let unsup_compact = rhumbly(repo)
        .args([
            "--format",
            "compact",
            "diagnostics",
            "--workspace",
            "--language",
            "rust",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "ws_unsupported",
        ])
        .assert()
        .success();
    let unsup_compact_out =
        String::from_utf8(unsup_compact.get_output().stdout.clone()).expect("utf8");
    assert_eq!(
        unsup_compact_out.trim(),
        "workspace diagnostics unsupported by server"
    );
}

fn symbol_shortcut_resolves_unique_and_reports_ambiguous() {
    let repo = tempdir().expect("symbol workspace");
    fs::write(
        repo.path().join("lib.rs"),
        "pub fn unique_sym() {}\npub fn dup_sym() {}\n",
    )
    .expect("write lib.rs");
    fs::write(repo.path().join("other.rs"), "pub fn dup_sym() {}\n").expect("write other.rs");

    rhumbly(repo.path()).arg("index").assert().success();

    // Unique match resolves path + offset automatically.
    let unique_res = rhumbly(repo.path())
        .args([
            "--format",
            "json",
            "semantic",
            "hover",
            "--symbol",
            "unique_sym",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "symbol_hover",
        ])
        .assert()
        .success();
    let unique_out = String::from_utf8(unique_res.get_output().stdout.clone()).expect("utf8");
    let unique_val: Value = serde_json::from_str(&unique_out).expect("unique json");
    assert_eq!(unique_val["path"], "lib.rs");
    assert_eq!(unique_val["hover"]["text"], "type Needle");

    // MCP semantic tool with `symbol` and no `path` matches CLI output.
    assert_parity(
        repo.path(),
        "semantic",
        json!({
            "operation": "hover",
            "symbol": "unique_sym",
            "trust_lsp": true,
            "server": server(),
            "server_args": ["--rhumbly-mock-lsp", "symbol_hover"]
        }),
        &unique_out,
    );

    // Ambiguous match fails clearly with candidate list.
    let ambig_err = rhumbly(repo.path())
        .args([
            "semantic",
            "hover",
            "--symbol",
            "dup_sym",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "marker",
        ])
        .assert()
        .failure();
    let ambig_stderr = String::from_utf8_lossy(&ambig_err.get_output().stderr);
    assert!(ambig_stderr.contains("dup_sym"), "{ambig_stderr}");
    assert!(ambig_stderr.contains("lib.rs:2"), "{ambig_stderr}");
    assert!(ambig_stderr.contains("other.rs:1"), "{ambig_stderr}");
    assert!(!repo.path().join("started").exists());

    // Disambiguating with --path succeeds.
    let disambig_res = rhumbly(repo.path())
        .args([
            "--format",
            "json",
            "semantic",
            "hover",
            "--symbol",
            "dup_sym",
            "--path",
            "other.rs",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "symbol_hover",
        ])
        .assert()
        .success();
    let disambig_val: Value =
        serde_json::from_slice(&disambig_res.get_output().stdout).expect("disambig json");
    assert_eq!(disambig_val["path"], "other.rs");
    assert_eq!(disambig_val["hover"]["text"], "type Needle");

    // Missing symbol fails clearly without spawning LSP.
    let missing_err = rhumbly(repo.path())
        .args([
            "semantic",
            "hover",
            "--symbol",
            "missing_sym",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "marker",
        ])
        .assert()
        .failure();
    let missing_stderr = String::from_utf8_lossy(&missing_err.get_output().stderr);
    assert!(
        missing_stderr
            .contains("not found in index; run rhumbly index or supply --path --line --col"),
        "{missing_stderr}"
    );
    assert!(!repo.path().join("started").exists());
}

fn external_targets_gated_on_mcp_and_daemon() {
    let outer = tempdir().expect("outer");
    let repo = outer.path().join("repo");
    fs::create_dir_all(&repo).expect("mkdir");
    fs::write(repo.join("lib.rs"), "😀needle\r\n").expect("write lib");
    let outside = outer.path().join("outside.rs");
    fs::write(&outside, "😀outside\r\n").expect("write outside");
    let outside_uri =
        rhumbly_adapters::lsp_live::uri::path_to_file_uri(&outside, None).expect("outside uri");
    fs::write(repo.join("outside_uri.txt"), &outside_uri).expect("write outside_uri");

    // Default CLI rejects outside target.
    let default_out = rhumbly(&repo)
        .args([
            "--format",
            "json",
            "semantic",
            "workspace-symbols",
            "--language",
            "rust",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "normal",
        ])
        .assert()
        .success();
    let default_val: Value =
        serde_json::from_slice(&default_out.get_output().stdout).expect("json");
    assert_eq!(default_val["symbols"].as_array().expect("arr").len(), 1);
    assert_eq!(default_val["rejected_targets"], 1);

    // Opt-in CLI --allow-external-targets grounds outside target read-only with external: true.
    let ext_out = rhumbly(&repo)
        .args([
            "--format",
            "json",
            "semantic",
            "workspace-symbols",
            "--language",
            "rust",
            "--allow-external-targets",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "normal",
        ])
        .assert()
        .success();
    let ext_str = String::from_utf8(ext_out.get_output().stdout.clone()).expect("utf8");
    let ext_val: Value = serde_json::from_str(&ext_str).expect("json");
    assert_eq!(ext_val["symbols"].as_array().expect("arr").len(), 2);
    assert_eq!(ext_val["rejected_targets"], 0);
    assert!(
        ext_val["symbols"]
            .as_array()
            .expect("arr")
            .iter()
            .any(|s| s["name"] == "Outside" && s["external"] == true)
    );

    // MCP without --allow-external-targets rejects allow_external_targets: true.
    let mcp_args = json!({
        "operation": "workspace-symbols",
        "language": "rust",
        "allow_external_targets": true,
        "trust_lsp": true,
        "server": server(),
        "server_args": ["--rhumbly-mock-lsp", "normal"]
    });
    let denied = mcp(&repo, LIVE_OVERRIDE_FLAGS, "semantic", mcp_args.clone());
    assert_eq!(denied["result"]["isError"], true);
    assert!(
        denied["result"]["content"][0]["text"]
            .as_str()
            .expect("text")
            .contains("--allow-external-targets")
    );

    // MCP with --allow-external-targets succeeds and matches CLI JSON.
    let allowed = mcp(
        &repo,
        &[
            "--trust-lsp",
            "--allow-lsp-server-override",
            "--allow-external-targets",
        ],
        "semantic",
        mcp_args,
    );
    assert_eq!(allowed["result"]["isError"], false, "{allowed}");
    let allowed_text = allowed["result"]["content"][0]["text"]
        .as_str()
        .expect("MCP text");
    assert_eq!(allowed_text.trim_end().lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(allowed_text).expect("parse MCP JSON"),
        serde_json::from_str::<Value>(&ext_str).expect("parse CLI JSON"),
    );

    // Daemon without allow_external_targets -> CLI with --allow-external-targets falls back to one-shot cleanly!
    let workspace = rhumbly_workspace::discover(&repo).expect("discover");
    let socket = rhumbly_daemon::default_socket_path(&workspace.index_dir()).expect("socket");
    let mut token_os = socket.clone().into_os_string();
    token_os.push(".token");
    let token_path = PathBuf::from(token_os);

    let mut cfg = DaemonConfig::new(&repo, &socket);
    cfg.token_path = Some(token_path.clone());
    cfg.trust_lsp = true;
    cfg.allow_lsp_server_override = true;
    cfg.allow_external_targets = false;
    let handle = DaemonServer::start(cfg).expect("start daemon");

    let fallback_out = rhumbly(&repo)
        .args([
            "--format",
            "json",
            "semantic",
            "workspace-symbols",
            "--language",
            "rust",
            "--allow-external-targets",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "daemon_count",
        ])
        .assert()
        .success();
    let fallback_val: Value =
        serde_json::from_slice(&fallback_out.get_output().stdout).expect("json");
    assert_eq!(fallback_val["symbols"].as_array().expect("arr").len(), 2);
    assert_eq!(handle.lsp_pool().session_count(), 0);

    // Compact format parity between daemon and one-shot for call-hierarchy & workspace-symbols.
    let compact_ch_oneshot = cli(
        &repo,
        "compact",
        &[
            "semantic",
            "call-hierarchy",
            "--byte-offset",
            "4",
            "--direction",
            "both",
        ],
        "daemon_count",
    );
    assert!(
        compact_ch_oneshot.contains("incoming caller lib.rs:1:2 [inferred]"),
        "{compact_ch_oneshot}"
    );

    handle.shutdown().expect("shutdown");
    let _ = fs::remove_file(&token_path);

    // Daemon WITH allow_external_targets=true serves it directly from warm pool!
    let mut cfg_ext = DaemonConfig::new(&repo, &socket);
    cfg_ext.token_path = Some(token_path.clone());
    cfg_ext.trust_lsp = true;
    cfg_ext.allow_lsp_server_override = true;
    cfg_ext.allow_external_targets = true;
    let handle_ext = DaemonServer::start(cfg_ext).expect("start ext daemon");

    let daemon_ext_out = rhumbly(&repo)
        .args([
            "--format",
            "json",
            "semantic",
            "workspace-symbols",
            "--language",
            "rust",
            "--allow-external-targets",
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "daemon_count",
        ])
        .assert()
        .success();
    let daemon_ext_val: Value =
        serde_json::from_slice(&daemon_ext_out.get_output().stdout).expect("json");
    assert_eq!(daemon_ext_val["symbols"].as_array().expect("arr").len(), 2);
    assert_eq!(handle_ext.lsp_pool().session_count(), 1);

    let compact_ch_daemon = cli(
        &repo,
        "compact",
        &[
            "semantic",
            "call-hierarchy",
            "--byte-offset",
            "4",
            "--direction",
            "both",
        ],
        "daemon_count",
    );
    assert_eq!(compact_ch_daemon, compact_ch_oneshot);

    handle_ext.shutdown().expect("shutdown ext daemon");
    let _ = fs::remove_file(&token_path);
    remove_daemon_state(&socket);
}

/// On Windows the daemon state is in the user profile, outside the temporary workspace.
fn remove_daemon_state(socket: &Path) {
    if cfg!(windows) {
        fs::remove_dir_all(socket.parent().expect("parent")).expect("remove test state");
    }
}

fn daemon_routing_and_one_shot_fallback() {
    let repo = tempdir().expect("create daemon workspace");
    fs::write(repo.path().join("lib.rs"), "😀needle\r\n").expect("write fixture");
    let workspace = rhumbly_workspace::discover(repo.path()).expect("discover workspace");
    let socket = rhumbly_daemon::default_socket_path(&workspace.index_dir()).expect("socket");
    let mut token_os = socket.clone().into_os_string();
    token_os.push(".token");
    let token_path = PathBuf::from(token_os);

    let mut cfg = DaemonConfig::new(repo.path(), &socket);
    cfg.token_path = Some(token_path.clone());
    cfg.trust_lsp = true;
    cfg.allow_lsp_server_override = true;
    let handle = DaemonServer::start(cfg).expect("start trusted daemon");

    let hover_cmd = &["semantic", "hover", "--byte-offset", "4"];
    let json1 = cli(repo.path(), "json", hover_cmd, "daemon_count");
    let json2 = cli(repo.path(), "json", hover_cmd, "daemon_count");
    assert_eq!(json1, json2);
    let parsed: Value = serde_json::from_str(&json1).expect("parse hover json");
    assert_eq!(parsed["schema"], "rhumbly.semantic.v1");
    assert_eq!(parsed["hover"]["text"], "type Needle");
    assert_eq!(
        cli(repo.path(), "compact", hover_cmd, "daemon_count").trim(),
        "type Needle"
    );

    let diag_compact = cli(
        repo.path(),
        "compact",
        &["diagnostics", "--severity", "warning", "--limit", "1"],
        "daemon_count",
    );
    assert!(
        diag_compact.contains("lib.rs:1:2 [warning] (W001): mock warning"),
        "{diag_compact}"
    );
    assert_eq!(handle.lsp_pool().session_count(), 1);
    assert_eq!(
        fs::read_to_string(repo.path().join("daemon_init_count")).expect("init count"),
        "1"
    );
    handle.shutdown().expect("shutdown trusted daemon");
    let _ = fs::remove_file(&token_path);

    // Untrusted daemon refuses LSP -> CLI seamlessly falls back to one-shot with stderr note.
    let mut untrusted_cfg = DaemonConfig::new(repo.path(), &socket);
    untrusted_cfg.token_path = Some(token_path.clone());
    let untrusted = DaemonServer::start(untrusted_cfg).expect("start untrusted daemon");
    let fallback_assert = common_args(
        rhumbly(repo.path())
            .args(["--format", "json"])
            .args(hover_cmd),
        "daemon_count",
    )
    .arg("--trust-lsp")
    .assert()
    .success();
    let fallback_stderr = String::from_utf8_lossy(&fallback_assert.get_output().stderr);
    assert!(
        fallback_stderr.contains("note: running daemon rejected LSP request"),
        "{fallback_stderr}"
    );
    let fallback_json =
        String::from_utf8(fallback_assert.get_output().stdout.clone()).expect("UTF-8 output");
    assert_eq!(
        serde_json::from_str::<Value>(&fallback_json).expect("fallback json"),
        parsed
    );
    assert_eq!(untrusted.lsp_pool().session_count(), 0);
    assert_eq!(
        fs::read_to_string(repo.path().join("daemon_init_count")).expect("init count"),
        "2"
    );
    untrusted.shutdown().expect("shutdown untrusted daemon");
    let _ = fs::remove_file(&token_path);
    remove_daemon_state(&socket);

    // No daemon running -> CLI falls back to one-shot.
    let oneshot_json = cli(repo.path(), "json", hover_cmd, "daemon_count");
    assert_eq!(
        serde_json::from_str::<Value>(&oneshot_json).expect("oneshot json"),
        parsed
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("daemon_init_count")).expect("init count"),
        "3"
    );
}
