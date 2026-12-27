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
        repo.path().join("package.json"),
        "{\n  \"name\":\"frontend\",\n  \"dependencies\":{\n    \"shared\":\"^2.0.0\"\n  }\n}",
    )
    .expect("write manifest");
    rhumbly(repo.path(), &["index"]).assert().success();
    repo
}

#[test]
fn deps_reports_the_same_dependency_in_each_format() {
    let repo = indexed_repo();

    rhumbly(repo.path(), &["deps", "shared"])
        .assert()
        .success()
        .stdout(predicate::str::contains("package.json:4  bytes "))
        .stdout(predicate::str::contains(
            "shared  explicit  ^2.0.0  runtime",
        ));

    let mut reports = Vec::new();
    for format in ["json", "jsonl"] {
        let output = rhumbly(repo.path(), &["deps", "shared", "--format", format])
            .assert()
            .success()
            .stderr(predicate::str::is_empty());
        let report: Value =
            serde_json::from_slice(&output.get_output().stdout).expect("parse deps report");
        assert_eq!(report["schema"], "rhumbly.deps.v1");
        assert_eq!(report["facts"][0]["name"], "shared");
        assert_eq!(report["facts"][0]["certainty"], "explicit");
        assert_eq!(report["facts"][0]["path"], "package.json");
        assert_eq!(report["facts"][0]["line"], 4);
        assert_eq!(report["facts"][0]["dependency_group"], "runtime");
        let range = &report["facts"][0]["byte_range"];
        let start = usize::try_from(range["start"].as_u64().expect("start")).expect("offset");
        let end = usize::try_from(range["end"].as_u64().expect("end")).expect("offset");
        let source = fs::read_to_string(repo.path().join("package.json")).expect("manifest");
        assert_eq!(&source[start..end], r#""shared":"^2.0.0""#);
        reports.push(report);
    }

    assert_eq!(reports[0], reports[1]);
}

#[test]
fn deps_omits_changed_manifest_and_strict_fails_with_empty_stdout() {
    let repo = indexed_repo();
    fs::write(
        repo.path().join("package.json"),
        r#"{"name":"frontend","dependencies":{"replacement":"^1.0.0"}}"#,
    )
    .expect("change manifest");

    let output = rhumbly(repo.path(), &["deps", "--format", "json"])
        .assert()
        .success();
    let report: Value =
        serde_json::from_slice(&output.get_output().stdout).expect("parse deps report");
    assert_eq!(report["facts"], serde_json::json!([]));

    rhumbly(repo.path(), &["deps", "--strict"])
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::is_empty());
}

#[test]
fn deps_refuses_a_revision_other_than_the_published_revision() {
    let repo = indexed_repo();
    let revision = "a".repeat(40);
    rhumbly(repo.path(), &["deps", "--rev", &revision])
        .assert()
        .failure()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("not the published revision"));
}

#[test]
fn deps_puts_manifest_groups_before_ungrouped_locks() {
    let repo = tempdir().expect("create workspace");
    for (path, content) in [
        (
            "package.json",
            r#"{"peerDependencies":{"peer-lib":"1"},"optionalDependencies":{"optional-lib":"1"}}"#,
        ),
        (
            "package-lock.json",
            r#"{"packages":{"node_modules/peer-lib":{"version":"1"}}}"#,
        ),
        (
            "composer.json",
            r#"{"require":{"vendor/runtime":"1"},"require-dev":{"vendor/dev":"1"}}"#,
        ),
        (
            "Cargo.toml",
            "[build-dependencies]\nbuild-lib = \"1\"\n[dev-dependencies]\ndev-lib = \"1\"\n[dependencies]\nopt-lib = { version = \"1\", optional = true }",
        ),
    ] {
        fs::write(repo.path().join(path), content).expect("write manifest");
    }
    rhumbly(repo.path(), &["index"]).assert().success();

    let output = rhumbly(repo.path(), &["deps", "--format", "json"])
        .assert()
        .success();
    let report: Value = serde_json::from_slice(&output.get_output().stdout).expect("parse deps");
    let facts = report["facts"].as_array().expect("facts");
    let groups: Vec<_> = facts
        .iter()
        .map(|fact| (fact["name"].as_str(), fact["dependency_group"].as_str()))
        .collect();
    assert_eq!(
        groups,
        [
            (Some("build-lib"), Some("build")),
            (Some("dev-lib"), Some("dev")),
            (Some("opt-lib"), Some("optional")),
            (Some("vendor/runtime"), Some("runtime")),
            (Some("vendor/dev"), Some("dev")),
            (Some("peer-lib"), Some("peer")),
            (Some("optional-lib"), Some("optional")),
            (Some("peer-lib"), None),
        ]
    );
}

#[test]
fn go_mod_reports_direct_and_indirect_requirements() {
    let repo = tempdir().expect("create workspace");
    fs::write(
        repo.path().join("go.mod"),
        "module example.org/app
go 1.23
require example.org/direct v1.2.3
require (
    example.org/transitive v2.3.4 // indirect
)
exclude example.org/excluded v1.0.0
",
    )
    .expect("write Go module");
    rhumbly(repo.path(), &["index"]).assert().success();

    let output = rhumbly(
        repo.path(),
        &["deps", "--ecosystem", "go", "--format", "json"],
    )
    .assert()
    .success();
    let report: Value =
        serde_json::from_slice(&output.get_output().stdout).expect("parse deps report");
    let facts = report["facts"].as_array().expect("dependency facts");
    assert_eq!(facts.len(), 3, "{report}");
    assert_eq!(facts[0]["kind"], "identity");
    assert_eq!(facts[0]["name"], "example.org/app");
    for (name, version, group, line) in [
        ("example.org/direct", "v1.2.3", "require", 3),
        ("example.org/transitive", "v2.3.4", "indirect", 5),
    ] {
        let fact = facts.iter().find(|fact| fact["name"] == name).expect(name);
        assert_eq!(fact["dependency_group"], group);
        assert_eq!(fact["version"], version);
        assert_eq!(fact["path"], "go.mod");
        assert_eq!(fact["line"], line);
        assert_eq!(fact["certainty"], "explicit");
    }
}
