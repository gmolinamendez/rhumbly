#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use tempfile::{TempDir, tempdir};

fn rhumbly(repo: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.args(args).arg("--repo").arg(repo);
    command
}

fn indexed_repo() -> TempDir {
    let repo = tempdir().expect("create workspace");
    fs::write(
        repo.path().join("lib.rs"),
        "trait Handler {}\nstruct Zip;\nstruct Alpha;\nimpl Handler for Zip {}\nimpl Handler for Alpha {}\n",
    )
    .expect("write fixture");
    rhumbly(repo.path(), &["index"]).assert().success();
    repo
}

fn output(repo: &Path, format: &str) -> Vec<u8> {
    rhumbly(repo, &["implementations", "Handler", "--format", format])
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone()
}

#[test]
fn each_output_format_is_deterministic_and_reports_both_implementers() {
    let repo = indexed_repo();
    let mut json_report = None;
    for format in ["compact", "json", "jsonl"] {
        let first = output(repo.path(), format);
        assert_eq!(first, output(repo.path(), format), "{format}");
        if format == "compact" {
            let compact = String::from_utf8(first).expect("UTF-8 compact output");
            assert!(compact.contains("Alpha"));
            assert!(compact.contains("Zip"));
            continue;
        }
        if format == "jsonl" {
            assert_eq!(first.iter().filter(|&&byte| byte == b'\n').count(), 1);
        }
        let mut report: Value = serde_json::from_slice(&first).expect("implementation envelope");
        // Each format is charged for its own bytes.
        assert!(report["budget"]["used"].take().is_number());
        assert_eq!(report["schema"], "rhumbly.implementations.v1");
        let results = report["results"].as_array().expect("results array");
        let mut names: Vec<_> = results.iter().map(|item| item["name"].as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, [Some("Alpha"), Some("Zip")]);
        if let Some(expected) = &json_report {
            assert_eq!(&report, expected);
        } else {
            json_report = Some(report);
        }
    }
}

#[test]
fn strict_lookup_refuses_to_report_stale_implementers() {
    let repo = indexed_repo();
    fs::write(repo.path().join("lib.rs"), "trait Handler {}\n").expect("edit fixture");

    rhumbly(repo.path(), &["implementations", "Handler", "--strict"])
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("run `rhumbly index`"));
}
