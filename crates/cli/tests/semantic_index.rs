#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

#[cfg(unix)]
use predicates::prelude::*;
use serde_json::Value;
use std::fs;
#[cfg(unix)]
use std::path::Path;
use tempfile::tempdir;

#[cfg_attr(not(unix), allow(dead_code))]
#[path = "scip_index/fixture.rs"]
mod fixture;

#[cfg(unix)]
#[path = "semantic_index/deadline.rs"]
mod deadline;

use fixture::rhumbly;
#[cfg(unix)]
use fixture::{git, json, write_rust_call_fixture};

#[cfg(unix)]
fn configure_fake_rust_indexer(repo: &Path, before_output: &str) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;

    let scip = write_rust_call_fixture(repo);

    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n[lib]\npath = \"lib.rs\"\n",
    )
    .expect("write Cargo manifest");

    let secure_parent = std::env::var_os("RHUMBLY_TEST_SECURE_TOOL_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .or_else(|| std::env::var_os("USERPROFILE"))
        .expect("set RHUMBLY_TEST_SECURE_TOOL_DIR to a writable directory with secure ancestors");
    let tools = tempfile::Builder::new()
        .prefix(".rhumbly-test-indexer-")
        .tempdir_in(&secure_parent)
        .expect("create secure fixture. Set RHUMBLY_TEST_SECURE_TOOL_DIR if HOME is inaccessible");
    let tool = tools.path().join("rust-analyzer");
    fs::write(tools.path().join("fixture.scip"), scip).expect("write SCIP fixture");
    fs::write(
        &tool,
        format!(
            r#"#!/bin/sh
if [ "$#" -eq 1 ] && [ "$1" = --version ]; then
    printf '%s\n' 'rust-analyzer 1.100'
    exit 0
fi
[ "$#" -eq 4 ] && [ "$1" = scip ] && [ "$2" = . ] && [ "$3" = --output ] || exit 1
[ -f lib.rs ] || exit 1
case "$4" in "$PWD"/*) exit 1 ;; /*) ;; *) exit 1 ;; esac
{before_output}
/bin/cp "${{0%/*}}/fixture.scip" "$4"
"#
        ),
    )
    .expect("write fake analyzer");
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700))
        .expect("make analyzer executable");
    tools
}

#[cfg(unix)]
fn write_rust_tool_config(config_root: &Path, tool: &Path) {
    fs::create_dir_all(config_root.join("rhumbly")).expect("create config directory");
    fs::write(
        config_root.join("rhumbly/config.toml"),
        format!(
            "[semantic.tools]\nrust = {:?}\n",
            tool.to_str().expect("UTF-8 path")
        ),
    )
    .expect("write config");
}

#[cfg(unix)]
#[test]
fn trusted_semantic_index_runs_the_configured_tool_and_verifies_callers() {
    let repo = tempdir().expect("create workspace");
    let repo = repo.path();
    let tools = configure_fake_rust_indexer(repo, "printf 'Token: fixture-value\\nready\\n' >&2");
    let config = tempdir().expect("create user config directory");
    write_rust_tool_config(config.path(), &tools.path().join("rust-analyzer"));
    let output = rhumbly(
        repo,
        &[
            "index",
            "--semantic",
            "--trust-tool",
            "--semantic-languages",
            "rust",
            "--format",
            "json",
        ],
    )
    .env("XDG_CONFIG_HOME", config.path())
    .env("PATH", config.path())
    .assert()
    .success();
    let report: Value = serde_json::from_slice(&output.get_output().stdout).expect("index report");
    assert_eq!(report["schema"], "rhumbly.index.v2", "{report}");
    assert_eq!(report["semantic"]["partial"], false, "{report}");
    let languages = report["semantic"]["languages"]
        .as_array()
        .expect("languages");
    assert_eq!(languages.len(), 1);
    assert_eq!(languages[0]["language"], "rust");
    assert_eq!(languages[0]["tool"], "rust-analyzer");
    assert_eq!(languages[0]["version"], "rust-analyzer 1.100");
    assert_eq!(languages[0]["status"], "ok");
    assert_eq!(languages[0]["documents_ingested"], 1);
    // Successful runs carry no stderr tail.
    assert_eq!(languages[0]["stderr_tail"], "");
    assert_eq!(
        languages[0]["executable"],
        tools
            .path()
            .join("rust-analyzer")
            .canonicalize()
            .expect("canonical tool")
            .to_str()
            .expect("UTF-8")
    );
    assert_eq!(languages[0]["occurrences_ingested"], 3);

    let callers = json(repo, &["callers", "target", "--format", "json"]);
    let links = callers["results"][0]["links"]
        .as_array()
        .expect("caller links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["certainty"], "verified_static");
    assert_eq!(links[0]["resolver"], "rhumbly.scip.rust-analyzer/1");
}

#[test]
fn mcp_semantic_index_requires_startup_trust_and_rejects_invalid_languages() {
    let repo = tempdir().expect("create workspace");
    let request = |arguments| {
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "index", "arguments": arguments}
        })
    };
    let untrusted = request(serde_json::json!({"semantic": true, "semantic_languages": ["rust"]}));
    let invalid = request(serde_json::json!({"semantic": true, "semantic_languages": "rust"}));
    for (args, request, expected_message) in [
        (&["mcp"][..], untrusted, "--trust-semantic-index"),
        (
            &["mcp", "--trust-semantic-index"][..],
            invalid,
            "argument `semantic_languages` must be an array",
        ),
    ] {
        let output = rhumbly(repo.path(), args)
            .write_stdin(format!("{request}\n"))
            .assert()
            .success();
        let response: Value =
            serde_json::from_slice(&output.get_output().stdout).expect("MCP response");
        assert_eq!(response["error"]["code"], -32602, "{response}");
        assert!(
            response["error"]["message"]
                .as_str()
                .expect("error message")
                .contains(expected_message),
            "{response}"
        );
        assert!(!repo.path().join(".rhumbly").exists(), "{response}");
    }
}

#[test]
fn missing_go_indexer_reports_partial_coverage_despite_repository_config() {
    let repo = tempdir().expect("create workspace");
    let empty_path = tempdir().expect("create empty PATH");
    fs::write(
        repo.path().join("go.mod"),
        "module example.invalid/fixture\n",
    )
    .expect("write Go manifest");
    fs::write(
        repo.path().join("main.go"),
        "package main\nfunc main() {}\n",
    )
    .expect("write Go source");

    fs::create_dir(repo.path().join(".rhumbly")).expect("create repo config directory");
    fs::write(
        repo.path().join(".rhumbly/config.toml"),
        "[semantic.tools]\ngo = 'bogus-relative-tool'\n",
    )
    .expect("write repository config");

    let output = rhumbly(
        repo.path(),
        &[
            "index",
            "--semantic",
            "--trust-tool",
            "--semantic-languages",
            "go",
            "--format",
            "json",
        ],
    )
    .env("XDG_CONFIG_HOME", empty_path.path())
    .env("PATH", empty_path.path())
    .assert()
    .success();
    let report: Value = serde_json::from_slice(&output.get_output().stdout).expect("index report");
    assert_eq!(report["schema"], "rhumbly.index.v2", "{report}");
    assert_eq!(report["semantic"]["partial"], true, "{report}");
    let languages = report["semantic"]["languages"]
        .as_array()
        .expect("languages");
    assert_eq!(languages.len(), 1);
    assert_eq!(languages[0]["language"], "go");
    assert_eq!(languages[0]["tool"], "scip-go");
    assert_eq!(languages[0]["status"], "unavailable");
    assert_eq!(languages[0]["documents_ingested"], 0);
}

#[cfg(unix)]
#[test]
fn semantic_index_rejects_generated_scip_after_tracked_source_changes() {
    let repo = tempdir().expect("create workspace");
    let repo = repo.path();
    if !git(repo, &["init", "--quiet"]) {
        return;
    }
    let tools = configure_fake_rust_indexer(
        repo,
        r#"printf '%s\n' '// tool changed source' >> lib.rs || exit 1"#,
    );
    git(repo, &["add", "Cargo.toml", "lib.rs"]);
    git(repo, &["commit", "--quiet", "-m", "initial"]);

    rhumbly(
        repo,
        &[
            "index",
            "--semantic",
            "--trust-tool",
            "--semantic-languages",
            "rust",
            "--format",
            "json",
        ],
    )
    .arg("--semantic-tool")
    .arg(format!(
        "rust={}",
        tools.path().join("rust-analyzer").display()
    ))
    .env("XDG_CONFIG_HOME", repo.join("absent-user-config"))
    .assert()
    .failure()
    .stdout(predicate::str::is_empty())
    .stderr(predicate::str::contains(
        "workspace source changed during semantic indexing",
    ))
    .stderr(predicate::str::contains("lib.rs"));
}

#[cfg(unix)]
#[test]
fn semantic_trust_error_names_the_resolved_executable() {
    let repo = tempdir().expect("create workspace");
    let tools = configure_fake_rust_indexer(repo.path(), "exit 4");
    let tool = tools.path().join("rust-analyzer");
    let resolved_tool = tool.canonicalize().expect("resolve rust-analyzer");
    rhumbly(
        repo.path(),
        &["index", "--semantic", "--semantic-languages", "rust"],
    )
    .arg("--semantic-tool")
    .arg(format!("rust={}", tool.display()))
    .env("XDG_CONFIG_HOME", repo.path().join("absent-user-config"))
    .assert()
    .failure()
    .stdout(predicate::str::is_empty())
    .stderr(predicate::str::contains("requires --trust-tool"))
    .stderr(predicate::str::contains(
        resolved_tool.to_string_lossy().as_ref(),
    ));
}
