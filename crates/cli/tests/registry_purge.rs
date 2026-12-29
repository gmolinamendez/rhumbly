#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
#[cfg(unix)]
use predicates::prelude::*;
use serde_json::Value;
use tempfile::{TempDir, tempdir_in};

fn secure_dir() -> TempDir {
    let parent = std::env::var_os("RHUMBLY_TEST_SECURE_TOOL_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .or_else(|| std::env::var_os("USERPROFILE"))
        .expect("set RHUMBLY_TEST_SECURE_TOOL_DIR, HOME or USERPROFILE to a trusted directory");
    tempdir_in(parent).expect("create trusted registry fixture")
}

fn rhumbly(repo: &Path, args: &[&str]) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    process.args(args).arg("--repo").arg(repo);
    process
}

fn add_project(repo: &Path, registry: &Path) {
    rhumbly(repo, &["registry", "add", "fixture"])
        .arg(repo)
        .arg("--registry")
        .arg(registry)
        .assert()
        .success();
}

#[test]
fn purge_is_opt_in_and_removes_only_rhumbly_index_files() {
    let directory = secure_dir();
    let repo = directory.path().join("repo");
    fs::create_dir(&repo).expect("create repository");
    let source = repo.join("main.rs");
    fs::write(&source, "fn keep_source() {}\n").expect("write source");
    let registry = directory.path().join("registry.json");

    rhumbly(&repo, &["index"]).assert().success();
    add_project(&repo, &registry);
    let retained = rhumbly(
        &repo,
        &["registry", "remove", "fixture", "--format", "json"],
    )
    .arg("--registry")
    .arg(&registry)
    .assert()
    .success();
    assert_eq!(
        serde_json::from_slice::<Value>(&retained.get_output().stdout)
            .expect("parse remove report")["purged"],
        false
    );
    assert!(repo.join(".rhumbly/index.sqlite").is_file());

    add_project(&repo, &registry);
    let removed = rhumbly(
        &repo,
        &[
            "registry", "remove", "fixture", "--purge", "--format", "json",
        ],
    )
    .arg("--registry")
    .arg(&registry)
    .assert()
    .success();
    assert_eq!(
        serde_json::from_slice::<Value>(&removed.get_output().stdout).expect("parse purge report")
            ["purged"],
        true
    );
    assert!(source.is_file());
    assert!(!repo.join(".rhumbly/index.sqlite").exists());
    assert!(repo.join(".rhumbly/index.lock").is_file());
}

#[cfg(unix)]
#[test]
fn purge_refuses_symlinked_rhumbly_directory_without_touching_target() {
    use std::os::unix::fs::symlink;

    let directory = secure_dir();
    let repo = directory.path().join("repo");
    let external = directory.path().join("external");
    fs::create_dir(&repo).expect("create repository");
    fs::create_dir(&external).expect("create external target");
    let marker = external.join("index.sqlite");
    fs::write(&marker, b"preserve").expect("write marker");
    symlink(&external, repo.join(".rhumbly")).expect("link Rhumbly data path");
    let registry = directory.path().join("registry.json");
    add_project(&repo, &registry);

    rhumbly(&repo, &["registry", "remove", "fixture", "--purge"])
        .arg("--registry")
        .arg(&registry)
        .assert()
        .failure()
        .stderr(predicate::str::contains("refusing to purge"));

    assert_eq!(
        fs::read(marker).expect("read preserved marker"),
        b"preserve"
    );
    let list = rhumbly(&repo, &["registry", "list"])
        .arg("--registry")
        .arg(&registry)
        .assert()
        .success();
    assert!(String::from_utf8_lossy(&list.get_output().stdout).contains("fixture"));
}
