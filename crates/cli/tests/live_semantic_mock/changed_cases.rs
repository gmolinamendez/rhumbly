//! `diagnostics --changed` sweeps only the files that differ from HEAD.
use super::{rhumbly, server};
use serde_json::{Value, json};
use std::{fs, path::Path, process};
use tempfile::{TempDir, tempdir};

const SOURCE: &str = "fn value() {}\n";

pub(super) fn run() {
    changed_states_are_checked_and_others_left_out();
    clean_repository_starts_no_server();
    conflicting_and_non_git_requests_are_errors();
    unchecked_files_are_named();
}

fn git(repo: &Path, args: &[&str]) {
    let status = process::Command::new("git")
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.join("absent-git-config"))
        .args(["-c", "user.name=Rhumbly Tests"])
        .args(["-c", "user.email=rhumbly@example.invalid"])
        .args(["-c", "commit.gpgSign=false"])
        .args(args)
        .status()
        .expect("run Git");
    assert!(status.success(), "git {args:?}");
}

fn write(repo: &Path, name: &str, text: &str) {
    fs::write(repo.join(name), text).expect("write fixture");
}

fn repository(files: &[&str]) -> TempDir {
    let directory = tempdir().expect("create repository");
    git(directory.path(), &["init", "-q"]);
    for name in files {
        write(directory.path(), name, &format!("{SOURCE}// {name}\n"));
    }
    write(directory.path(), ".gitignore", "ignored.rs\nstarted\n");
    directory
}

fn commit(repo: &Path) {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "initial"]);
}

fn sweep(repo: &Path, format: &str, flags: &[&str], mode: &str) -> process::Output {
    rhumbly(repo)
        .args(["--format", format, "diagnostics", "--trust-lsp"])
        .args(flags)
        .args(["--language", "rust", "--limit", "1024", "--server"])
        .arg(server())
        .args(["--server-arg=--rhumbly-mock-lsp", "--server-arg", mode])
        .output()
        .expect("run diagnostics")
}

fn stdout(repo: &Path, format: &str, flags: &[&str], mode: &str) -> String {
    let output = sweep(repo, format, flags, mode);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8 output")
}

fn report(repo: &Path, flags: &[&str]) -> Value {
    serde_json::from_str(&stdout(repo, "json", flags, "normal")).expect("sweep report")
}

fn paths(report: &Value) -> Vec<&str> {
    let files = report["files"].as_object().expect("files");
    files.keys().map(String::as_str).collect()
}

fn changed_states_are_checked_and_others_left_out() {
    let directory = repository(&["staged.rs", "edited.rs", "gone.rs", "old.rs", "same.rs"]);
    let repo = directory.path();
    commit(repo);
    write(repo, "staged.rs", "fn staged() {}\n");
    git(repo, &["add", "staged.rs"]);
    write(repo, "edited.rs", "fn edited() {}\n");
    git(repo, &["rm", "-q", "gone.rs"]);
    git(repo, &["mv", "old.rs", "renamed.rs"]);
    write(repo, "untracked.rs", SOURCE);
    write(repo, "ignored.rs", SOURCE);
    write(repo, "notes.txt", "changed, but no language\n");

    let value = report(repo, &["--changed"]);
    let expected = ["edited.rs", "renamed.rs", "staged.rs", "untracked.rs"];
    assert_eq!(paths(&value), expected, "{value}");
    assert_eq!(value["scope"], "changed");
    assert_eq!(value["coverage"]["rust"]["checked"], 4, "{value}");
    assert_eq!(value["coverage"]["rust"].get("unchecked"), None);
    assert_eq!(value["truncated"], false);
    let compact = stdout(repo, "compact", &["--changed"], "normal");
    assert!(compact.starts_with("4 changed files\n"), "{compact}");
    assert_eq!(
        report(repo, &["--workspace", "--budget", "65536"]).get("scope"),
        None
    );
}

fn clean_repository_starts_no_server() {
    let directory = repository(&["lib.rs"]);
    let repo = directory.path();
    let uncommitted = report(repo, &["--changed"]);
    assert_eq!(paths(&uncommitted), ["lib.rs"], "no commits: all changed");

    commit(repo);
    let compact = stdout(repo, "compact", &["--changed"], "marker");
    assert_eq!(compact.trim_end(), "no changed files to check");
    let value: Value = serde_json::from_str(&stdout(repo, "json", &["--changed"], "marker"))
        .expect("sweep report");
    assert_eq!(value["coverage"], json!({}), "{value}");
    assert!(!repo.join("started").exists(), "no server may start");
}

fn conflicting_and_non_git_requests_are_errors() {
    let directory = repository(&["lib.rs"]);
    for flags in [&["--path", "lib.rs"][..], &["--workspace"]] {
        let flags = [&["--changed"][..], flags].concat();
        let output = sweep(directory.path(), "compact", &flags, "marker");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains("cannot be used with"), "{stderr}");
    }
    let plain = tempdir().expect("create directory");
    write(plain.path(), "lib.rs", SOURCE);
    let output = sweep(plain.path(), "compact", &["--changed"], "marker");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && output.stdout.is_empty());
    assert!(stderr.contains("requires a Git repository"), "{stderr}");
    assert!(!plain.path().join("started").exists());
}

fn unchecked_files_are_named() {
    let names: Vec<String> = (0..86).map(|index| format!("f{index:02}.rs")).collect();
    let directory = repository(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let repo = directory.path();
    for flag in ["--changed", "--workspace"] {
        let flags = [flag, "--budget", "1048576"];
        let value = report(repo, &flags);
        let coverage = &value["coverage"]["rust"];
        assert_eq!(coverage["eligible"], 86, "{coverage}");
        assert_eq!(coverage["checked"], 64, "{coverage}");
        assert_eq!(coverage["unchecked"], json!(names[64..84]), "{coverage}");
        assert_eq!(value["truncated"], true);
        let compact = stdout(repo, "compact", &flags, "normal");
        let line = format!("\nnot checked (22): {}, ...\n", names[64..84].join(", "));
        assert!(compact.contains(&line), "{compact}");
    }
}
