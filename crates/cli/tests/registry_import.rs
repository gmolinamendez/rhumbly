#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use std::{fs, path::Path};
use tempfile::tempdir;

fn rhumbly_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rhumbly"))
}

fn init_git_repo(root: &Path) -> bool {
    let output = std::process::Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("absent-git-config"))
        .args(["init", "--quiet"])
        .output();
    if output
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        return false;
    }
    output.expect("run git init").status.success()
}

#[test]
fn cli_registry_add_list_remove_supports_git_and_directory_deterministically() {
    let dir = tempdir().expect("tempdir");
    let registry = dir.path().join("registry.json");
    let git_dir = dir.path().join("service-git");
    let plain_dir = dir.path().join("docs-plain");
    fs::create_dir(&git_dir).expect("create git dir");
    fs::create_dir(&plain_dir).expect("create plain dir");
    if !init_git_repo(&git_dir) {
        return;
    }

    let add_plain = rhumbly_cmd()
        .args(["registry", "add", "--registry"])
        .arg(&registry)
        .arg("z-docs")
        .arg(&plain_dir)
        .args(["--label", "plain docs", "--format", "json"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    let plain_json: Value =
        serde_json::from_slice(&add_plain.get_output().stdout).expect("parse add json");
    assert_eq!(plain_json["schema"], "rhumbly.registry.add.v1");
    assert_eq!(plain_json["repo"]["kind"], "directory");

    rhumbly_cmd()
        .args(["registry", "--registry"])
        .arg(&registry)
        .args(["add", "a-service"])
        .arg(&git_dir)
        .args(["--format", "compact"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout(predicate::str::contains("registry add: a-service  git"));

    let list = rhumbly_cmd()
        .args(["registry", "list", "--registry"])
        .arg(&registry)
        .args(["--format", "json"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    let list_json: Value =
        serde_json::from_slice(&list.get_output().stdout).expect("parse list json");
    assert_eq!(list_json["schema"], "rhumbly.registry.list.v1");
    assert_eq!(list_json["count"], 2);
    assert_eq!(list_json["repos"][0]["id"], "a-service");
    assert_eq!(list_json["repos"][0]["kind"], "git");
    assert_eq!(list_json["repos"][1]["id"], "z-docs");
    assert_eq!(list_json["repos"][1]["kind"], "directory");

    let remove = rhumbly_cmd()
        .args(["registry", "remove", "--registry"])
        .arg(&registry)
        .args(["a-service", "--format", "json"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    let remove_json: Value =
        serde_json::from_slice(&remove.get_output().stdout).expect("parse remove json");
    assert_eq!(remove_json["schema"], "rhumbly.registry.remove.v1");
    assert_eq!(remove_json["removed"]["id"], "a-service");

    rhumbly_cmd()
        .args(["registry", "list"])
        .assert()
        .failure()
        .stdout(predicate::str::is_empty());
}

#[cfg(unix)]
#[test]
fn cli_registry_refuses_symlinked_root_and_symlinked_registry() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().expect("tempdir");
    let real_repo = dir.path().join("real");
    fs::create_dir(&real_repo).expect("create repo");
    let link_repo = dir.path().join("link-repo");
    symlink(&real_repo, &link_repo).expect("symlink repo");
    let registry = dir.path().join("registry.json");

    rhumbly_cmd()
        .args(["registry", "add", "--registry"])
        .arg(&registry)
        .arg("bad-link")
        .arg(&link_repo)
        .assert()
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("symlink"));

    let mut valid_reg = rhumbly_workspace::RepoRegistry::new();
    let ok_id = rhumbly_workspace::RepoId::new("ok").expect("id");
    valid_reg
        .register(ok_id, &real_repo, None)
        .expect("register");
    valid_reg.save(&registry).expect("save");
    let link_registry = dir.path().join("link-registry.json");
    symlink(&registry, &link_registry).expect("symlink registry");

    rhumbly_cmd()
        .args(["registry", "list", "--registry"])
        .arg(&link_registry)
        .assert()
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("symlink"));
}

#[test]
fn cli_import_validates_snapshot_and_rejects_bad_scope_or_symlinks() {
    let dir = tempdir().expect("tempdir");
    let snapshot_path = dir.path().join("snapshot.jsonl");
    let hash = "11".repeat(32);
    let rev = "aa".repeat(20);
    let content = [
        format!(
            r#"{{"type":"header","schema_version":1,"repo_id":"billing-api","revision":"{rev}","generation":3,"extractor_versions":{{"rust-ts":"0.1.0"}}}}"#
        ),
        format!(
            r#"{{"type":"file","path":"src/lib.rs","file_hash":"{hash}","size":42}}"#
        ),
        format!(
            r#"{{"type":"symbol","path":"src/lib.rs","file_hash":"{hash}","byte_range":{{"start":0,"end":10}},"qualified_name":"billing::charge","kind":"function","extractor":"rust-ts","certainty":"explicit"}}"#
        ),
    ]
    .join("\n")
        + "\n";
    fs::write(&snapshot_path, content).expect("write snapshot");

    let ok_json = rhumbly_cmd()
        .arg("import")
        .arg("--input")
        .arg(&snapshot_path)
        .args(["--repo-id", "billing-api", "--format", "json"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    let report: Value =
        serde_json::from_slice(&ok_json.get_output().stdout).expect("parse import json");
    assert_eq!(report["schema"], "rhumbly.import.v1");
    assert_eq!(report["valid"], true);
    assert_eq!(report["counts"]["files"], 1);
    assert_eq!(report["counts"]["symbols"], 1);
    assert_eq!(report["certainty_counts"]["explicit"], 1);

    rhumbly_cmd()
        .arg("import")
        .arg("--input")
        .arg(&snapshot_path)
        .args(["--repo-id", "billing-api", "--format", "compact"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout(predicate::str::contains("import: valid  repo billing-api"));

    // Out-of-scope repo_id must fail with empty stdout and nonzero exit.
    rhumbly_cmd()
        .arg("import")
        .arg("--input")
        .arg(&snapshot_path)
        .args(["--repo-id", "wrong-repo"])
        .assert()
        .failure()
        .stdout(predicate::str::is_empty());

    // Invalid traversal record must fail with empty stdout and nonzero exit.
    let bad_path = dir.path().join("bad.jsonl");
    fs::write(
        &bad_path,
        format!(
            "{{\"type\":\"header\",\"schema_version\":1,\"repo_id\":\"billing-api\",\"revision\":null,\"generation\":1,\"extractor_versions\":{{}}}}\n{{\"type\":\"file\",\"path\":\"../escape.rs\",\"file_hash\":\"{hash}\",\"size\":1}}\n"
        ),
    )
    .expect("write bad snapshot");
    rhumbly_cmd()
        .arg("import")
        .arg("--input")
        .arg(&bad_path)
        .args(["--repo-id", "billing-api"])
        .assert()
        .failure()
        .stdout(predicate::str::is_empty());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let link_input = dir.path().join("link.jsonl");
        symlink(&snapshot_path, &link_input).expect("symlink snapshot");
        rhumbly_cmd()
            .arg("import")
            .arg("--input")
            .arg(&link_input)
            .args(["--repo-id", "billing-api"])
            .assert()
            .failure()
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::contains("symlink"));
    }
}
