#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use assert_cmd::Command;
use serde_json::Value;
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir_in};

fn secure_dir() -> TempDir {
    let parent = std::env::var_os("RHUMBLY_TEST_SECURE_TOOL_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .or_else(|| std::env::var_os("USERPROFILE"))
        .expect("set RHUMBLY_TEST_SECURE_TOOL_DIR, HOME or USERPROFILE to a trusted directory");
    tempdir_in(parent).expect("create trusted Git fixture")
}

fn git(repo: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.join("absent-git-config"))
        .args([
            "-c",
            "user.name=Rhumbly Tests",
            "-c",
            "user.email=rhumbly@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .expect("run Git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn status_git_reports_staged_unstaged_and_untracked_paths() {
    let directory = secure_dir();
    let repo = directory.path();
    fs::write(repo.join("main.rs"), "fn main() {}\n").expect("write source");
    fs::write(repo.join("deleted.rs"), "fn deleted() {}\n").expect("write second source");
    git(repo, &["init", "-q"]);
    git(repo, &["add", "main.rs", "deleted.rs"]);
    git(repo, &["commit", "-q", "-m", "initial"]);

    Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(["index", "--repo"])
        .arg(repo)
        .assert()
        .success();

    fs::write(repo.join("main.rs"), "fn main() { let staged = 1; }\n")
        .expect("stage source change");
    git(repo, &["add", "main.rs"]);
    git(repo, &["rm", "-q", "deleted.rs"]);
    fs::write(repo.join("main.rs"), "fn main() { let unstaged = 2; }\n")
        .expect("write unstaged source change");
    fs::write(repo.join("new.rs"), "fn new_file() {}\n").expect("write untracked source");

    let output = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(["status", "--repo"])
        .arg(repo)
        .args(["--git", "--format", "json"])
        .output()
        .expect("run rhumbly status");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).expect("parse status");
    assert_eq!(report["schema"], "rhumbly.status.v1");
    assert_eq!(
        report["staged"],
        serde_json::json!(["deleted.rs", "main.rs"])
    );
    assert_eq!(report["unstaged"], serde_json::json!(["main.rs"]));
    assert_eq!(report["untracked"], serde_json::json!(["new.rs"]));
}
