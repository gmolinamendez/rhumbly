#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;
use tempfile::{TempDir, tempdir};

const SOURCE: &str = "// café\nfn caller() { callee(); }\nfn callee() {}\n";

fn rhumbly(repo: &Path, args: &[&str]) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    process.args(args).arg("--repo").arg(repo);
    process
}

fn workspace() -> TempDir {
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join("main.rs"), SOURCE).expect("write source");
    repo
}

fn index(repo: &Path) {
    rhumbly(repo, &["index"]).assert().success();
}

fn export(repo: &Path, options: &[&str]) -> Vec<u8> {
    rhumbly(repo, &["export"])
        .args(options)
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .get_output()
        .stdout
        .clone()
}

#[test]
fn default_jsonl_and_json_export_the_same_snapshot_records() {
    let repo = workspace();
    index(repo.path());

    let jsonl = export(repo.path(), &[]);
    let mut lines = jsonl
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice::<Value>(line).expect("decode JSONL line"));
    let header = lines.next().expect("snapshot header");
    let json = export(repo.path(), &["--format", "json"]);
    let report: Value = serde_json::from_slice(&json).expect("decode JSON report");

    assert_eq!(report["schema"], "rhumbly.export.v1");
    assert_eq!(header["type"], "snapshot");
    assert_eq!(header["schema"], report["schema"]);
    assert_eq!(header["snapshot"], report["snapshot"]);
    assert_eq!(header["truncation"], report["truncation"]);
    assert!(header.get("results").is_none());
    assert_eq!(report["snapshot"]["generation"], 1);
    assert_eq!(report["snapshot"]["freshness"], "fresh");
    assert!(report["snapshot"].get("revision").is_some());
    assert!(report["snapshot"].get("coverage").is_some());
    assert!(
        report["truncation"]
            .get("reason")
            .expect("reason")
            .is_null()
    );

    let records = report["results"].as_array().expect("export results");
    let jsonl_records: Vec<_> = lines
        .map(|mut line| {
            let schema = line
                .as_object_mut()
                .expect("export record")
                .remove("schema");
            assert_eq!(schema.as_ref(), Some(&report["schema"]));
            line
        })
        .collect();
    assert_eq!(&jsonl_records, records);

    let file = record(records, "file");
    assert_eq!(file["size"], SOURCE.len());
    assert_eq!(file["language"], "rust");

    let symbol = record(records, "symbol");
    assert_eq!(symbol["language"], "rust");
    assert_eq!(symbol["kind"], "function");
    assert!(symbol["id"].as_str().is_some_and(|id| !id.is_empty()));

    let reference = record(records, "reference");
    assert_eq!(reference["name"], "callee");
    let caller = records
        .iter()
        .find(|record| record["qualified_name"] == "caller")
        .expect("enclosing definition");
    assert_eq!(reference["enclosing_symbol"], caller["id"]);
    let call_start = SOURCE.find("callee();").expect("call in fixture");
    assert_eq!(
        reference["range"],
        serde_json::json!({"start": call_start, "end": call_start + "callee()".len()})
    );
    let mut names: Vec<_> = records
        .iter()
        .filter(|record| record["type"] == "symbol")
        .map(|symbol| symbol["qualified_name"].as_str().expect("qualified name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["callee", "caller"]);

    for entry in records {
        assert_eq!(entry["path"], "main.rs");
        assert_eq!(
            entry["file_hash"],
            blake3::hash(SOURCE.as_bytes()).to_hex().as_str()
        );
        if entry["type"] != "file" {
            assert_eq!(entry["certainty"], "explicit");
            assert!(
                entry["extractor"]
                    .as_str()
                    .is_some_and(|name| !name.is_empty())
            );
            let start = entry["range"]["start"].as_u64().expect("byte start");
            let end = entry["range"]["end"].as_u64().expect("byte end");
            assert!(start < end && end <= SOURCE.len() as u64);
        }
    }
}

fn record<'a>(records: &'a [Value], kind: &str) -> &'a Value {
    records
        .iter()
        .find(|record| record["type"] == kind)
        .expect("record of requested kind")
}

#[test]
fn repeated_exports_return_identical_bytes() {
    let repo = workspace();
    fs::write(repo.path().join("a.rs"), "fn another() {}\n").expect("write second source");
    index(repo.path());

    for format in ["json", "jsonl"] {
        let options = ["--format", format];
        assert_eq!(export(repo.path(), &options), export(repo.path(), &options));
    }
}

#[test]
fn export_limit_returns_a_prefix_and_reports_truncation_only_when_more_exist() {
    let repo = workspace();
    index(repo.path());

    let all: Value = serde_json::from_slice(&export(repo.path(), &["--format", "json"]))
        .expect("decode unbounded export");
    let full_results = all["results"].as_array().expect("full results");
    let exact_limit = full_results.len().to_string();

    for (limit, expected, reason) in [
        ("1", &full_results[..1], Value::from("limit")),
        (exact_limit.as_str(), full_results.as_slice(), Value::Null),
    ] {
        let report: Value = serde_json::from_slice(&export(
            repo.path(),
            &["--format", "json", "--limit", limit],
        ))
        .expect("decode bounded export");
        assert_eq!(
            report["results"].as_array().expect("limited results"),
            expected
        );
        assert_eq!(report["truncation"]["reason"], reason);
    }
}

#[test]
fn strict_export_refuses_a_changed_index_without_writing_results() {
    let repo = workspace();
    index(repo.path());
    fs::write(repo.path().join("main.rs"), "fn replacement() {}\n").expect("change source");

    rhumbly(repo.path(), &["export", "--strict"])
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("stale"));
}

#[test]
fn export_without_a_published_index_fails_without_writing_results() {
    let repo = workspace();

    rhumbly(repo.path(), &["export"])
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("no published index"));
}

#[test]
fn export_excludes_secret_files_and_does_not_embed_source_text() {
    let repo = workspace();
    fs::write(repo.path().join(".env"), "EXPORT_SECRET=fixture_value\n").expect("write secret");
    fs::write(
        repo.path().join("main.rs"),
        format!("// private_fixture_comment\n{SOURCE}"),
    )
    .expect("write source");
    index(repo.path());

    let stdout = export(repo.path(), &[]);
    let output = std::str::from_utf8(&stdout).expect("UTF-8 JSONL");
    for excluded in [
        ".env",
        "EXPORT_SECRET",
        "fixture_value",
        "private_fixture_comment",
    ] {
        assert!(
            !output.contains(excluded),
            "unexpected {excluded} in export"
        );
    }
    assert!(output.contains("main.rs"));
}

#[cfg(unix)]
#[test]
fn export_excludes_symlinks_to_files_outside_the_workspace() {
    let repo = workspace();
    let outside = tempdir().expect("create outside directory");
    let target = outside.path().join("outside.rs");
    fs::write(&target, "fn outside_workspace() {}\n").expect("write outside source");
    std::os::unix::fs::symlink(target, repo.path().join("escape.rs")).expect("create symlink");
    index(repo.path());

    let stdout = export(repo.path(), &[]);
    let output = std::str::from_utf8(&stdout).expect("UTF-8 JSONL");
    assert!(!output.contains("escape.rs"));
    assert!(!output.contains("outside_workspace"));
    assert!(output.contains("main.rs"));
}

#[cfg(unix)]
#[test]
fn stale_export_omits_indexed_paths_replaced_by_symlinks() {
    let repo = workspace();
    let outside = tempdir().expect("create outside directory");
    let target = outside.path().join("outside.rs");
    fs::write(&target, SOURCE).expect("write identical outside source");
    index(repo.path());
    let path = repo.path().join("main.rs");
    fs::remove_file(&path).expect("remove indexed file");
    std::os::unix::fs::symlink(target, path).expect("replace file with symlink");

    let report: Value = serde_json::from_slice(&export(repo.path(), &["--format", "json"]))
        .expect("decode stale export");
    assert_eq!(report["snapshot"]["freshness"], "stale");
    assert_eq!(report["results"], serde_json::json!([]));
}
