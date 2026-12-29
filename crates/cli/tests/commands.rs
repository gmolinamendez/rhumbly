#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use predicates::prelude::*;
use rhumbly_core::simplified;
use serde_json::Value;
use tempfile::tempdir;

fn rhumbly(command: &str, repo: &Path, format: &str) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    process
        .arg(command)
        .arg("--repo")
        .arg(repo)
        .args(["--format", format]);
    process
}

fn json_report(command: &str, repo: &Path) -> Value {
    let result = rhumbly(command, repo, "json")
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    let report: Value = serde_json::from_slice(&result.get_output().stdout).expect("parse report");
    assert_eq!(report["schema"], format!("rhumbly.{command}.v1"));
    report
}

fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.join("absent-git-config"))
        .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
        .args([
            "-c",
            "user.name=Rhumbly Tests",
            "-c",
            "user.email=rhumbly@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output();
    if output
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        eprintln!("skipping Git fixture because git is unavailable");
        return None;
    }
    let output = output.expect("run Git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8(output.stdout).expect("Git output is UTF-8"))
}

#[test]
fn json_status_tracks_index_lifecycle() {
    let directory = tempdir().expect("create workspace");
    let source = directory.path().join("main.rs");
    fs::write(&source, "fn main() {}").expect("write source");
    let repo = directory.path();

    json_report("init", repo);
    assert_eq!(json_report("status", repo)["freshness"], "unavailable");
    json_report("index", repo);
    assert_eq!(json_report("status", repo)["freshness"], "fresh");

    fs::write(source, "fn main() { return; }").expect("edit source");
    assert_eq!(json_report("status", repo)["freshness"], "stale");
}

#[test]
fn json_status_reconciles_a_new_git_commit_without_file_changes() {
    let directory = tempdir().expect("create workspace");
    let repo = directory.path();
    if git(repo, &["init", "--quiet"]).is_none() {
        return;
    }
    git(
        repo,
        &["commit", "--allow-empty", "--quiet", "-m", "Initial"],
    )
    .expect("create initial commit");
    let initial_revision = git(repo, &["rev-parse", "HEAD"]).expect("read initial HEAD");
    assert_eq!(
        json_report("index", repo)["revision"],
        initial_revision.trim()
    );
    assert_eq!(json_report("status", repo)["freshness"], "fresh");

    git(
        repo,
        &["commit", "--allow-empty", "--quiet", "-m", "Second"],
    )
    .expect("create second commit");
    let next_revision = git(repo, &["rev-parse", "HEAD"]).expect("read second HEAD");
    let stale = json_report("status", repo);
    assert_eq!(stale["freshness"], "stale");
    assert_eq!(stale["revision_changed"], true);
    assert_eq!(
        (
            stale["added"].as_u64(),
            stale["modified"].as_u64(),
            stale["deleted"].as_u64()
        ),
        (Some(0), Some(0), Some(0))
    );

    assert_eq!(json_report("index", repo)["revision"], next_revision.trim());
    let fresh = json_report("status", repo);
    assert_eq!(fresh["freshness"], "fresh");
    assert_eq!(fresh["revision_changed"], false);
}

#[test]
fn jsonl_status_emits_one_json_object_on_one_line() {
    let directory = tempdir().expect("create workspace");
    let result = rhumbly("status", directory.path(), "jsonl")
        .assert()
        .success();
    let stdout = std::str::from_utf8(&result.get_output().stdout).expect("UTF-8 output");

    assert_eq!(stdout.lines().count(), 1);
    let report: Value = serde_json::from_str(stdout).expect("parse JSONL report");
    assert_eq!(report["schema"], "rhumbly.status.v1");
    assert_eq!(report["freshness"], "unavailable");
}

#[test]
fn json_status_names_the_reason_when_a_workspace_moves() {
    let directory = tempdir().expect("create fixture directory");
    let original = directory.path().join("original");
    let relocated = directory.path().join("relocated");
    fs::create_dir(&original).expect("create workspace");
    json_report("index", &original);
    fs::rename(original, &relocated).expect("move workspace with its index");

    let report = json_report("status", &relocated);

    assert_eq!(report["freshness"], "unavailable");
    assert_eq!(report["reason"], "root_mismatch");
    let index_dir = relocated
        .canonicalize()
        .expect("canonical relocated path")
        .join(".rhumbly");
    let remedy = report["remedy"].as_str().expect("root mismatch remedy");
    assert!(remedy.contains(&format!("delete {}", simplified(&index_dir).display())));
    assert!(remedy.contains("run `rhumbly init`"));

    Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(["search", "main", "--repo"])
        .arg(&relocated)
        .assert()
        .failure()
        .stderr(predicate::str::contains("another workspace root"))
        .stderr(predicate::str::contains(r"\?\").not());
}

#[test]
fn compact_init_displays_real_paths() {
    let directory = tempdir().expect("create fixture directory");
    let repo = directory
        .path()
        .canonicalize()
        .expect("canonical path")
        .join("with spaces");
    fs::create_dir(&repo).expect("create workspace");

    rhumbly("init", &repo, "compact")
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            " {} ",
            simplified(&repo).display()
        )));
}

#[test]
fn output_never_shows_verbatim_windows_paths() {
    let directory = tempdir().expect("create workspace");
    let repo = directory.path().canonicalize().expect("canonical path");
    for format in ["compact", "json"] {
        rhumbly("init", &repo, format)
            .assert()
            .success()
            .stdout(predicate::str::contains(r"\?\").not())
            .stdout(predicate::str::contains(r"\\?\\").not());
    }
    let report = json_report("init", &repo);
    assert_eq!(
        report["workspace_root"].as_str().map(Path::new),
        Some(simplified(&repo))
    );
    // The stored root stays canonical, so the index still belongs to this workspace.
    assert_eq!(
        json_report("index", simplified(&repo))["schema"],
        "rhumbly.index.v1"
    );
    rhumbly("doctor", simplified(&repo), "compact")
        .assert()
        .success();
}

#[test]
fn index_does_not_echo_a_malformed_ignore_pattern() {
    let directory = tempdir().expect("create workspace");
    let repo = directory.path();
    let invalid = "private-fixture{one,two";
    fs::write(repo.join(".rhumblyignore"), invalid).expect("write malformed ignore rule");

    rhumbly("index", repo, "json")
        .assert()
        .stderr(predicate::str::contains(invalid).not())
        .success();
}

#[cfg(unix)]
#[test]
fn json_index_reports_an_unreadable_file_without_aborting() {
    use std::{io::ErrorKind, os::unix::fs::PermissionsExt};

    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let source = root.join("unreadable.txt");
    fs::write(&source, "fixture").expect("write source");
    let permissions = fs::metadata(&source)
        .expect("read source metadata")
        .permissions();

    fs::set_permissions(&source, fs::Permissions::from_mode(0o000)).expect("deny source access");
    let access = fs::File::open(&source);
    let output = if access
        .as_ref()
        .is_err_and(|error| error.kind() == ErrorKind::PermissionDenied)
    {
        Some(rhumbly("index", root, "json").output())
    } else {
        None
    };
    fs::set_permissions(&source, permissions).expect("restore source permissions");
    if access.is_ok() {
        eprintln!("skipping permission fixture because the process can read mode-000 files");
        return;
    }
    let output = output.expect("source access denied").expect("run index");

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).expect("parse index report");
    assert_eq!(report["unreadable"], 1);
    let status = json_report("status", root);
    assert_eq!(status["freshness"], "stale");
    assert_eq!(status["unstable"], 1);
}

#[test]
fn runtime_errors_emit_only_stderr_and_exit_one() {
    let directory = tempdir().expect("create workspace");

    rhumbly("status", &directory.path().join("missing"), "json")
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::starts_with("error:"));
}

#[test]
fn index_and_status_report_directories_cut_by_the_depth_limit() {
    let directory = tempdir().expect("create workspace");
    let mut nested = directory.path().to_path_buf();
    for _ in 0..66 {
        nested.push("d");
    }
    fs::create_dir_all(&nested).expect("create deep directories");

    assert_eq!(
        json_report("index", directory.path())["skipped"]["too_deep"],
        1
    );
    assert_eq!(json_report("status", directory.path())["too_deep"], 1);
}

#[test]
fn help_shows_examples() {
    let mut help = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    let mut assert = help.arg("help").assert().success();
    for command in [
        "init", "index", "symbol", "callers", "search", "impact", "context", "update",
    ] {
        assert = assert.stdout(predicate::str::contains(format!("  rhumbly {command}")));
    }
}

#[test]
fn update_without_cargo_fails_and_keeps_the_binary() {
    let directory = tempdir().expect("create bin directory");
    // A copy, because `update` moves the running binary on Windows.
    let executable = directory
        .path()
        .join(format!("rhumbly{}", std::env::consts::EXE_SUFFIX));
    fs::copy(env!("CARGO_BIN_EXE_rhumbly"), &executable).expect("copy binary");

    Command::new(&executable)
        .arg("update")
        .env("PATH", directory.path().join("no-cargo"))
        .assert()
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("cargo was not found"));

    assert_eq!(
        fs::read(&executable).expect("read copy"),
        fs::read(env!("CARGO_BIN_EXE_rhumbly")).expect("read binary")
    );
}
