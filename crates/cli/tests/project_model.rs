#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use assert_cmd::Command;
use serde_json::Value;
use std::{fs, path::Path};

fn report(repo: &Path, args: &[&str]) -> Value {
    let assertion = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(["--repo"])
        .arg(repo)
        .args(["--format", "json"])
        .args(args)
        .assert()
        .success();
    serde_json::from_slice(&assertion.get_output().stdout).expect("JSON report")
}

#[test]
fn targets_reports_grounded_scripts_without_executing_them() {
    let repo = tempfile::tempdir().expect("workspace");
    let manifest = r#"{"scripts":{"start":"touch rhumbly-executed"}}"#;
    fs::write(repo.path().join("package.json"), manifest).expect("manifest");
    let value = report(repo.path(), &["targets"]);
    assert_eq!(value["schema"], "rhumbly.targets.v1");
    let targets = value["targets"].as_array().expect("targets");
    let target = targets
        .iter()
        .find(|item| item["name"] == "start")
        .expect("start");
    assert_eq!(target["path"], "package.json");
    assert_eq!(target["certainty"], "explicit");
    let range = &target["byte_range"];
    let start = usize::try_from(range["start"].as_u64().expect("start")).expect("offset");
    let end = usize::try_from(range["end"].as_u64().expect("end")).expect("offset");
    assert_eq!(&manifest[start..end], r#""touch rhumbly-executed""#);
    assert_eq!(target["command"], "npm run start");
    assert!(
        target["file_hash"]
            .as_str()
            .is_some_and(|hash| hash.len() == 64)
    );
    assert!(target["extractor"].is_string());
    assert!(!repo.path().join("rhumbly-executed").exists());
    assert!(!repo.path().join(".rhumbly").exists());
}

#[test]
fn workspace_reports_javascript_and_typescript_configurations() {
    let repo = tempfile::tempdir().expect("workspace");
    for name in ["jsconfig.json", "tsconfig.json"] {
        fs::write(repo.path().join(name), "{}").expect("manifest");
    }
    let value = report(repo.path(), &["workspace"]);
    let manifests = value["manifests"].as_array().expect("manifests");
    for name in ["jsconfig.json", "tsconfig.json"] {
        assert!(
            manifests.iter().any(|manifest| manifest["path"] == name),
            "{name}"
        );
    }
}

#[test]
fn deps_reports_python_lockfile_versions_with_provenance() {
    let repo = tempfile::tempdir().expect("workspace");
    fs::write(
        repo.path().join("pyproject.toml"),
        "[project]\nname = \"app\"\ndependencies = [\"example>=1\"]\n",
    )
    .expect("manifest");
    fs::write(
        repo.path().join("uv.lock"),
        "version = 1\n[[package]]\nname = \"example\"\nversion = \"1.2.3\"\n",
    )
    .expect("lockfile");
    report(repo.path(), &["index"]);
    let value = report(repo.path(), &["deps"]);
    let facts = value["facts"].as_array().expect("facts");
    assert!(facts.iter().any(|fact| fact["kind"] == "locked"
        && fact["path"] == "uv.lock"
        && fact["name"] == "example"
        && fact["version"] == "1.2.3"));
}

#[cfg(unix)]
#[test]
fn targets_skips_ignored_manifests_and_symlinked_sources() {
    let repo = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    fs::write(repo.path().join(".rhumblyignore"), "ignored/\n").expect("ignore rules");
    fs::create_dir(repo.path().join("ignored")).expect("ignored directory");
    fs::write(
        repo.path().join("ignored/package.json"),
        r#"{"scripts":{"ignored":"true"}}"#,
    )
    .expect("ignored manifest");
    fs::write(
        outside.path().join("package.json"),
        r#"{"scripts":{"external":"true"}}"#,
    )
    .expect("external manifest");
    std::os::unix::fs::symlink(
        outside.path().join("package.json"),
        repo.path().join("package.json"),
    )
    .expect("symlink");
    let value = report(repo.path(), &["targets"]);
    assert_eq!(value["targets"], serde_json::json!([]));
}

#[test]
fn deps_leaves_conflicting_lock_versions_unresolved() {
    let repo = tempfile::tempdir().expect("workspace");
    fs::write(
        repo.path().join("pyproject.toml"),
        "[project]\nname = \"app\"\ndependencies = [\"example>=1\"]\n",
    )
    .expect("manifest");
    fs::write(
        repo.path().join("uv.lock"),
        "version = 1\n[[package]]\nname = \"example\"\nversion = \"1.2.3\"\n\
        [[package]]\nname = \"example\"\nversion = \"2.0.0\"\n",
    )
    .expect("lockfile");
    report(repo.path(), &["index"]);
    let value = report(repo.path(), &["deps"]);
    let facts = value["facts"].as_array().expect("facts");
    let dependency = facts
        .iter()
        .find(|fact| {
            fact["kind"] == "dependency"
                && fact["path"] == "pyproject.toml"
                && fact["name"] == "example"
        })
        .expect("declaration retained");
    assert_eq!(dependency["version"], ">=1");
    assert_eq!(dependency["resolution_certainty"], "unresolved");
    assert!(dependency["resolved_version"].is_null());
}

#[test]
fn mcp_targets_matches_the_standalone_report() {
    let repo = tempfile::tempdir().expect("workspace");
    fs::write(
        repo.path().join("Makefile"),
        "check:\n\t@echo should-never-run\n",
    )
    .expect("makefile");
    let expected = report(repo.path(), &["targets"]);
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {"name": "targets", "arguments": {}}
    });
    let assertion = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .arg("--repo")
        .arg(repo.path())
        .arg("mcp")
        .write_stdin(format!("{request}\n"))
        .assert()
        .success();
    let response: Value =
        serde_json::from_slice(&assertion.get_output().stdout).expect("JSON-RPC response");
    assert_eq!(response["result"]["isError"], false);
    let result: Value = serde_json::from_str(
        response["result"]["content"][0]["text"]
            .as_str()
            .expect("text result"),
    )
    .expect("targets report");
    assert_eq!(result, expected);
}
