#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use tempfile::{TempDir, tempdir_in};

fn secure_dir() -> TempDir {
    let parent = std::env::var_os("RHUMBLY_TEST_SECURE_TOOL_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .or_else(|| std::env::var_os("USERPROFILE"))
        .expect("set RHUMBLY_TEST_SECURE_TOOL_DIR, HOME or USERPROFILE to a trusted directory");
    tempdir_in(parent).expect("create trusted diff fixture")
}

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
fn diff_compares_retained_generations_and_reports_collected_ids_as_unavailable() {
    let directory = secure_dir();
    let repo = directory.path();
    fs::write(
        repo.join("main.rs"),
        "fn changed() { target(); }\nfn removed() {}\nfn target() {}\n",
    )
    .expect("write initial source");
    rhumbly(repo, &["index"]).assert().success();

    fs::write(
        repo.join("main.rs"),
        "fn changed(value: i32) { target(); }\nfn added() {}\nfn target() {}\n",
    )
    .expect("write changed source");
    rhumbly(repo, &["index"]).assert().success();

    let diff = report(repo, &["diff", "--format", "json"]);
    assert_eq!(diff["schema"], "rhumbly.diff.v1");
    assert_eq!(diff["status"], "available");
    assert!(
        diff["symbols"]["added"]
            .as_array()
            .expect("added symbols")
            .iter()
            .any(|symbol| symbol["name"] == "added")
    );
    assert!(
        diff["symbols"]["removed"]
            .as_array()
            .expect("removed symbols")
            .iter()
            .any(|symbol| symbol["name"] == "removed")
    );
    assert!(
        diff["symbols"]["changed"]
            .as_array()
            .expect("changed symbols")
            .iter()
            .any(|symbol| {
                symbol["before"]["name"] == "changed"
                    && symbol["after"]["name"] == "changed"
                    && symbol["range_changed"] == true
            }),
        "{diff}"
    );
    assert!(
        diff["edges"]["added"]
            .as_array()
            .expect("added edges")
            .iter()
            .any(|edge| edge["certainty"] == "candidate" && edge["target_symbol"] == "target"),
        "{diff}"
    );

    rhumbly(repo, &["gc"])
        .assert()
        .success()
        .stdout(predicate::str::contains("0 generations"));
    let still_available = report(repo, &["diff", "1", "2", "--format", "json"]);
    assert_eq!(still_available["status"], "available");

    rhumbly(repo, &["gc", "--keep-generations", "1"])
        .assert()
        .success();
    let unavailable = report(repo, &["diff", "1", "2", "--format", "json"]);
    assert_eq!(unavailable["status"], "unavailable");
    assert_eq!(
        unavailable["unavailable_generations"],
        serde_json::json!([1])
    );
}

#[test]
fn diff_of_same_generation_returns_an_empty_result() {
    let directory = secure_dir();
    let repo = directory.path();
    fs::write(
        repo.join("main.rs"),
        "fn caller() { target(); }\nfn target() {}\n",
    )
    .expect("write fixture");
    rhumbly(repo, &["index"]).assert().success();

    let diff = report(repo, &["diff", "1", "1", "--format", "json"]);
    assert_eq!(diff["status"], "available");
    assert!(
        diff["symbols"]["added"]
            .as_array()
            .expect("added")
            .is_empty()
    );
    assert!(
        diff["symbols"]["removed"]
            .as_array()
            .expect("removed")
            .is_empty()
    );
    assert!(
        diff["symbols"]["changed"]
            .as_array()
            .expect("changed")
            .is_empty()
    );
    assert!(
        diff["edges"]["added"]
            .as_array()
            .expect("added edges")
            .is_empty()
    );
    assert!(
        diff["edges"]["removed"]
            .as_array()
            .expect("removed edges")
            .is_empty()
    );
}

#[test]
fn diff_packs_changes_to_the_complete_byte_budget() {
    let directory = secure_dir();
    let repo = directory.path();
    fs::write(repo.join("target.rs"), "fn target() {}\n").expect("initial target");
    for index in 0..40 {
        fs::write(
            repo.join(format!("caller_{index}.rs")),
            format!("fn caller_{index}() {{ target(); }}\n"),
        )
        .expect("write caller");
    }
    rhumbly(repo, &["index"]).assert().success();
    fs::write(repo.join("target.rs"), "fn target() { let _ = 0; }\n").expect("changed target");
    rhumbly(repo, &["index"]).assert().success();
    for format in ["json", "jsonl", "compact"] {
        let result = rhumbly(repo, &["diff", "--format", format, "--budget", "1200"])
            .assert()
            .success();
        let bytes = &result.get_output().stdout;
        assert!(bytes.len() <= 1200);
        if format != "compact" {
            let report: Value = serde_json::from_slice(bytes).expect("diff");
            assert_eq!(report["truncated"], true);
            assert!(
                !report["symbols"]["changed"]
                    .as_array()
                    .expect("changed symbols")
                    .is_empty()
            );
        }
    }
}
