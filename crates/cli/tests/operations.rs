#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use tempfile::tempdir;

fn rhumbly(repo: &Path, args: &[&str]) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    process.args(args).arg("--repo").arg(repo);
    process
}

fn report(repo: &Path, args: &[&str]) -> Value {
    let result = rhumbly(repo, args)
        .assert()
        .success()
        .stderr(predicate::str::is_empty());
    serde_json::from_slice(&result.get_output().stdout).expect("parse report")
}

#[test]
fn doctor_reports_an_uninitialized_workspace_without_creating_an_index() {
    let directory = tempdir().expect("create workspace");
    let repo = directory.path();

    let doctor = report(repo, &["doctor", "--format", "json"]);

    assert_eq!(doctor["schema"], "rhumbly.doctor.v1");
    assert_eq!(doctor["status"], "degraded");
    assert!(!repo.join(".rhumbly").exists());
}

#[test]
fn doctor_reports_a_corrupt_database_with_failure_status() {
    let directory = tempdir().expect("create workspace");
    let repo = directory.path();
    let index = repo.join(".rhumbly");
    fs::create_dir(&index).expect("create index directory");
    let database = index.join("index.sqlite");
    fs::write(&database, b"invalid SQLite database").expect("write corrupt database");

    let result = rhumbly(repo, &["doctor", "--format", "json"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("index health check failed"));
    let doctor: Value = serde_json::from_slice(&result.get_output().stdout).expect("parse report");

    assert_eq!(doctor["status"], "unhealthy");
    assert_eq!(
        fs::read(database).expect("read database"),
        b"invalid SQLite database"
    );
}

#[test]
fn indexed_workspace_operation_reports_are_deterministic_in_each_format() {
    let directory = tempdir().expect("create workspace");
    let repo = directory.path();
    fs::write(repo.join("main.rs"), "fn needle() {}\n").expect("write source");
    rhumbly(repo, &["index"]).assert().success();

    for (command, arguments) in [("doctor", vec!["doctor"]), ("gc", vec!["gc", "--dry-run"])] {
        let mut json = Value::Null;
        for format in ["json", "jsonl", "compact"] {
            let mut args = arguments.clone();
            args.extend(["--format", format]);
            let run = || {
                rhumbly(repo, &args)
                    .assert()
                    .success()
                    .stderr(predicate::str::is_empty())
                    .get_output()
                    .stdout
                    .clone()
            };
            let output = run();
            assert_eq!(output, run(), "{command} {format}");
            let stdout = std::str::from_utf8(&output).expect("UTF-8 output");
            match format {
                "json" => {
                    json = serde_json::from_str(stdout).expect("parse JSON");
                    assert_eq!(json["schema"], format!("rhumbly.{command}.v1"));
                    if command == "doctor" {
                        assert_eq!(json["status"], "healthy");
                        assert_eq!(json["journal_mode"], "wal");
                        assert_eq!(json["generations"]["active"], 1);
                        assert_eq!(json["generations"]["inactive"], 0);
                    } else {
                        assert_eq!(json["dry_run"], true);
                        assert_eq!(json["generations"], 0);
                        assert_eq!(json["active_generation"], 1);
                    }
                }
                "jsonl" => {
                    assert_eq!(stdout.lines().count(), 1);
                    assert_eq!(
                        serde_json::from_str::<Value>(stdout).expect("parse JSONL"),
                        json
                    );
                }
                _ => assert!(stdout.starts_with(if command == "doctor" {
                    "doctor: healthy"
                } else {
                    "gc: would prune 0 generations"
                })),
            }
        }
    }
}

#[test]
fn gc_vacuum_preserves_search_results_from_the_active_generation() {
    let directory = tempdir().expect("create workspace");
    let repo = directory.path();
    fs::write(repo.join("main.rs"), "fn needle() {}\n").expect("write source");
    rhumbly(repo, &["index"]).assert().success();
    let search = |repo| report(repo, &["search", "needle", "--format", "json"]);
    let before = search(repo);
    assert_eq!(before["results"][0]["path"], "main.rs");

    let preview = report(repo, &["gc", "--dry-run", "--vacuum", "--format", "json"]);
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["vacuum_ran"], false);

    let gc = report(repo, &["gc", "--vacuum", "--format", "json"]);

    assert_eq!(gc["vacuum_ran"], true);
    let after = search(repo);
    assert_eq!(after["snapshot"], before["snapshot"]);
    assert_eq!(after["results"], before["results"]);
}
