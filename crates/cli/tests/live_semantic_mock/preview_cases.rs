use super::{LIVE_OVERRIDE_FLAGS, mcp_session, rhumbly, server};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

const SOURCE: &str = "😀needle\r\nfn second() {}\n";

pub fn unused_import_fallback() {
    let workspace = tempdir().expect("preview workspace");
    let path = workspace.path().join("fixture.py");
    for (source, expected) in [
        ("import os\nprint(1)\n", true),
        ("import os, sys\nprint(sys)\n", false),
    ] {
        fs::write(&path, source).expect("write import fixture");
        for operation in ["quick-fix", "organize-imports"] {
            for mode in ["preview_unused_import", "preview_unused_import_unsupported"] {
                let mut cmd = rhumbly(workspace.path());
                cmd.args([
                    "--format",
                    "json",
                    "semantic",
                    operation,
                    "fixture.py",
                    "--trust-lsp",
                    "--server",
                    &server(),
                    "--server-arg=--rhumbly-mock-lsp",
                    "--server-arg",
                    mode,
                ]);
                if operation == "quick-fix" {
                    cmd.args(["--offset", "7"]);
                }
                let result = cmd.assert().success();
                let report: Value =
                    serde_json::from_slice(&result.get_output().stdout).expect("parse preview");
                let action = &report["actions"][0];
                if expected {
                    assert_eq!(action["source"], "rhumbly", "{report}");
                    assert_eq!(action["synthesized_from_diagnostic"], "F401");
                    let edit = &action["preview"]["edits"][0];
                    assert_eq!(edit["certainty"], "inferred");
                    assert_eq!(edit["byte_range"], json!({"start":0,"end":10}));
                    assert_eq!(edit["new_text"], "");
                } else {
                    assert!(
                        report["actions"].as_array().expect("actions").is_empty(),
                        "{report}"
                    );
                }
                assert_eq!(fs::read_to_string(&path).expect("read source"), source);
            }
        }
    }
    for (path, source, operation, offset, code, start, end) in [
        (
            "fixture.go",
            "package p\nimport \"fmt\"\n",
            "quick-fix",
            17,
            "UnusedImport",
            10,
            23,
        ),
        (
            "fixture.rs",
            "use std::fmt::Debug;\nfn fixture() {}\n",
            "organize-imports",
            0,
            "unused_imports",
            0,
            21,
        ),
    ] {
        fs::write(workspace.path().join(path), source).expect("write fixture");
        let mut cmd = rhumbly(workspace.path());
        cmd.args([
            "--format",
            "json",
            "semantic",
            operation,
            path,
            "--trust-lsp",
            "--server",
            &server(),
            "--server-arg=--rhumbly-mock-lsp",
            "--server-arg",
            "preview_unused_import",
        ]);
        if operation == "quick-fix" {
            cmd.args(["--offset", &offset.to_string()]);
        }
        let result = cmd.assert().success();
        let report: Value = serde_json::from_slice(&result.get_output().stdout).expect("preview");
        let action = &report["actions"][0];
        assert_eq!(action["source"], "rhumbly", "{report}");
        assert_eq!(action["synthesized_from_diagnostic"], code);
        assert_eq!(
            action["preview"]["edits"][0]["byte_range"],
            json!({"start":start, "end":end})
        );
        assert_eq!(
            fs::read_to_string(workspace.path().join(path)).expect("source"),
            source
        );
    }
}

pub fn run() {
    warm_settings_reload();
    let workspace = tempdir().expect("preview workspace");
    let repo = workspace.path();
    fs::write(repo.join("lib.rs"), SOURCE).expect("write source");

    fs::create_dir(repo.join("other")).expect("nested directory");
    fs::write(repo.join("other/second.rs"), "fn untouched() {}\n").expect("secondary source");
    let original = workspace_hashes(repo);
    for mode in ["preview_changes", "preview_document_changes"] {
        let value = request(repo, "rename", mode, &[]);
        assert_eq!(value["schema"], "rhumbly.semantic.rename.v1");
        assert_eq!(value["unsupported"], false);
        assert_eq!(value["rejected"], false);
        let edits = value["preview"]["edits"].as_array().expect("rename edits");
        assert_eq!(edits.len(), 1, "{value}");
        assert_eq!(edits[0]["path"], "lib.rs");
        assert_eq!(edits[0]["new_text"], "renamed");
        assert_eq!(edits[0]["certainty"], "inferred");
        assert_eq!(workspace_hashes(repo), original);
        assert_eq!(edits[0]["byte_range"], json!({"start":4,"end":10}));
    }

    let rejected = request(repo, "rename", "preview_prepare_rejected", &[]);
    assert_eq!(rejected["rejected"], true);
    assert!(rejected["preview"].is_null(), "{rejected}");
    for operation in ["rename", "code-actions"] {
        let unsupported = request(repo, operation, "preview_unsupported", &[]);
        assert_eq!(unsupported["unsupported"], true, "{unsupported}");
    }

    let actions = request(repo, "code-actions", "preview_changes", &[]);
    assert_eq!(actions["schema"], "rhumbly.semantic.code_actions.v1");
    let actions = actions["actions"].as_array().expect("actions");
    for action in actions {
        assert_eq!(action["command_not_executed"], "mock.run");
    }
    assert_eq!(actions.len(), 2);
    assert!(actions.iter().any(|action| action["preview"].is_object()));
    assert_eq!(workspace_hashes(repo), original);
    resolved_action_uses_selected_diagnostic(repo);
    assert_eq!(workspace_hashes(repo), original);
    let limited = request(repo, "code-actions", "preview_changes", &["--limit", "1"]);
    assert_eq!(limited["truncated"], true, "{limited}");
    assert_eq!(limited["actions"].as_array().expect("actions").len(), 1);
    assert!(!repo.join("command_executed").exists());

    let resource = request(repo, "rename", "preview_resource", &[]);
    assert_eq!(
        resource["preview"]["unsupported_operations"],
        json!(["create", "rename", "delete"])
    );
    let oversized = request(repo, "rename", "preview_oversized_edit", &[]);
    assert_eq!(oversized["preview"]["truncated"], true);
    let edits = oversized["preview"]["edits"]
        .as_array()
        .expect("bounded edits");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0]["new_text"], "renamed");
    assert_eq!(workspace_hashes(repo), original);

    invalid_targets(repo);
    assert_eq!(
        fs::read_to_string(repo.join("lib.rs")).expect("source"),
        SOURCE
    );
}

fn workspace_hashes(repo: &Path) -> BTreeMap<PathBuf, blake3::Hash> {
    fn visit(root: &Path, dir: &Path, hashes: &mut BTreeMap<PathBuf, blake3::Hash>) {
        for entry in fs::read_dir(dir).expect("read workspace") {
            let entry = entry.expect("workspace entry");
            let path = entry.path();
            if entry.file_type().expect("entry type").is_dir() {
                visit(root, &path, hashes);
            } else {
                let bytes = fs::read(&path).expect("workspace file");
                hashes.insert(
                    path.strip_prefix(root)
                        .expect("workspace-relative path")
                        .into(),
                    blake3::hash(&bytes),
                );
            }
        }
    }
    let mut hashes = BTreeMap::new();
    visit(repo, repo, &mut hashes);
    hashes
}

fn resolved_action_uses_selected_diagnostic(repo: &Path) {
    let value = request(
        repo,
        "code-actions",
        "preview_resolve",
        &["--end-offset", "10"],
    );
    let actions = value["actions"].as_array().expect("resolved actions");
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0]["title"], "Resolve this fix");
    assert_eq!(actions[0]["command_not_executed"], "mock.resolved");
    assert_eq!(actions[0]["preview"]["edits"][0]["new_text"], "renamed");
}

fn request(repo: &Path, operation: &str, mode: &str, options: &[&str]) -> Value {
    let mut command = rhumbly(repo);
    command.args([
        "--format",
        "json",
        "semantic",
        operation,
        "lib.rs",
        "--offset",
        "4",
        "--trust-lsp",
        "--server",
        &server(),
        "--server-arg=--rhumbly-mock-lsp",
        "--server-arg",
        mode,
    ]);
    if operation == "rename" {
        command.args(["--new-name", "renamed"]);
    }
    let result = command.args(options).assert().success();
    serde_json::from_slice(&result.get_output().stdout).expect("JSON preview")
}

fn invalid_targets(repo: &Path) {
    use rhumbly_adapters::lsp_live::uri::path_to_file_uri;
    let outside = tempdir().expect("outside workspace");
    let target = outside.path().join("outside.rs");
    fs::write(&target, SOURCE).expect("external source");
    let repo_uri = path_to_file_uri(repo, None).expect("workspace URI");
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut targets = vec![
        path_to_file_uri(&target, None).expect("outside URI"),
        format!("{repo_uri}/sub/%2e%2e/lib.rs"),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&target, repo.join("link.rs")).expect("escaping symlink");
        targets.push(format!("{repo_uri}/link.rs"));
    }
    let expected_rejected = targets.len() + 1;
    fs::write(
        repo.join("invalid_targets.json"),
        json!(targets).to_string(),
    )
    .expect("invalid target fixture");
    let value = request(repo, "rename", "preview_bad_edits", &[]);
    assert_eq!(
        value["preview"]["rejected_targets"], expected_rejected,
        "{value}"
    );
    assert_eq!(
        value["preview"]["edits"].as_array().expect("edits").len(),
        1
    );
    assert_eq!(fs::read_to_string(&target).expect("outside source"), SOURCE);
}

fn warm_settings_reload() {
    let workspace = tempdir().expect("warm settings workspace");
    let repo = workspace.path();
    fs::write(repo.join("lib.rs"), SOURCE).expect("source");
    fs::create_dir(repo.join(".rhumbly")).expect("configuration directory");
    fs::write(
        repo.join(".rhumbly/config.toml"),
        "[lsp.settings.rust.rust-analyzer.check]\ncommand = \"clippy\"\n",
    )
    .expect("initial configuration");
    let diagnostics = json!({
        "path":"lib.rs", "trust_lsp":true, "server":server(),
        "server_args":["--rhumbly-mock-lsp","mcp_warm_reload"]
    });
    let mut semantic = diagnostics.clone();
    semantic["operation"] = json!("symbols");
    let replies = mcp_session(
        repo,
        LIVE_OVERRIDE_FLAGS,
        [
            (2, "semantic", semantic.clone()),
            (3, "semantic", semantic.clone()),
            (4, "diagnostics", diagnostics.clone()),
            (5, "semantic", semantic.clone()),
            (6, "diagnostics", diagnostics),
            (7, "semantic", semantic),
        ],
    );
    for id in 2..=7 {
        let reply = replies
            .iter()
            .find(|reply| reply["id"] == id)
            .expect("reply");
        assert_eq!(reply["result"]["isError"], id == 7, "{reply}");
    }
    let events = fs::read_to_string(repo.join("lsp_events")).expect("LSP events");
    let (pid, _) = events.split_once(' ').expect("mock process ID");
    assert_eq!(
        events.lines().collect::<Vec<_>>(),
        [
            "initialize",
            "textDocument/documentSymbol",
            "textDocument/documentSymbol",
            "textDocument/diagnostic",
            "workspace/didChangeConfiguration",
            "textDocument/documentSymbol",
            "textDocument/diagnostic",
            "shutdown",
            "exit",
        ]
        .map(|method| format!("{pid} {method}")),
    );
    let configuration: Value = serde_json::from_slice(
        &fs::read(repo.join("reloaded_settings.json")).expect("change notification"),
    )
    .expect("configuration JSON");
    assert_eq!(
        configuration,
        json!({"rust-analyzer":{"check":{"command":"check"}}})
    );
    let latest: Value = serde_json::from_slice(
        &fs::read(repo.join("configuration.json")).expect("configuration response"),
    )
    .expect("configuration JSON");
    assert_eq!(latest[0], json!({"command":"check"}));
}
