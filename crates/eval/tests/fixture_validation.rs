#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use rhumbly_eval::{EvalError, RunOptions, Suite, ToolName, run};
use serde_json::json;
use tempfile::tempdir;

fn options(root: &Path) -> RunOptions {
    RunOptions {
        root: root.to_owned(),
        suite: Suite::Dev,
        out: Some(root.join("reports")),
        tools: vec![ToolName::Rhumbly],
        rg_path: None,
        budget_bytes: None,
        seed: None,
        invocation_directory: root.to_owned(),
        invocation: ["rhumbly", "eval", "run", "--suite", "dev"]
            .into_iter()
            .map(Into::into)
            .collect(),
    }
}

fn write_fixture(root: &Path, kind: &str, relevant: serde_json::Value) {
    fs::create_dir_all(root.join("eval/queries")).expect("create query directory");
    fs::create_dir_all(root.join("eval/fixtures/example")).expect("create fixture directory");
    fs::write(root.join("eval/fixtures/example/source.rs"), "// é\n")
        .expect("write source fixture");
    let query = json!({
        "id": "example",
        "suite": "dev",
        "fixture": "example",
        "task": "Locate target",
        "kind": kind,
        "target": "target",
        "relevant": relevant,
        "truth": {"source": "manual", "author": "test", "adjudicated": false},
        "tags": []
    });
    fs::write(root.join("eval/queries/dev.jsonl"), query.to_string()).expect("write fixture query");
}

#[test]
fn run_rejects_relevance_ranges_outside_source_or_inside_utf8_characters() {
    for (start_byte, end_byte) in [(0, 99), (4, 5)] {
        let directory = tempdir().expect("create workspace");
        let root = directory.path();
        write_fixture(
            root,
            "context",
            json!([{"path":"source.rs", "grade":2, "start_byte":start_byte, "end_byte":end_byte}]),
        );

        let result = run(&options(root));

        assert!(
            matches!(result, Err(EvalError::Invalid(message)) if message.contains("relevance range is outside source or splits a UTF-8 character")),
            "accepted {start_byte}..{end_byte}"
        );
    }
}

#[test]
fn run_rejects_mismatched_caller_identity_labels() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    write_fixture(
        root,
        "callers",
        json!([{"path":"source.rs", "grade":2, "start_byte":0, "end_byte":3}]),
    );
    write_caller_labels(root, "manual", "test", 1);

    let result = run(&options(root));

    assert!(
        matches!(result, Err(EvalError::Invalid(message)) if message.contains("caller truth location must match a relevant span"))
    );
}

#[test]
fn run_rejects_caller_truth_without_independent_provenance() {
    for (source, author) in [
        ("static:semgrep", "test"),
        ("manual", "labeler using TrEe-SiTtEr"),
        ("manual", "labeler using rHuMbLy output"),
    ] {
        let directory = tempdir().expect("create workspace");
        let root = directory.path();
        write_fixture(
            root,
            "callers",
            json!([{"path":"source.rs", "grade":2, "start_byte":0, "end_byte":3}]),
        );
        write_caller_labels(root, source, author, 0);

        let result = run(&options(root));

        assert!(
            matches!(result, Err(EvalError::Invalid(message)) if message.contains("independent source and author")),
            "{source:?} by {author:?} should fail provenance validation"
        );
    }
}

fn write_caller_labels(root: &Path, source: &str, author: &str, start_byte: usize) {
    fs::create_dir_all(root.join("eval/truth")).expect("create caller truth directory");
    fs::write(
        root.join("eval/truth/callers.toml"),
        format!(
            r#"schema = "rhumbly.eval.callers_truth.v1"
source = "{source}"
author = "{author}"
adjudicated = false

[[callers.example]]
path = "source.rs"
start_byte = {start_byte}
enclosing_symbol = "caller"
"#
        ),
    )
    .expect("write caller labels");
}

#[test]
fn default_output_collision_names_the_directory_and_preserves_the_first_run() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    write_fixture(root, "context", json!([{"path": "source.rs", "grade": 2}]));
    let mut options = options(root);
    options.out = None;
    let first = run(&options).expect("write to the default output directory");
    let summary = fs::read(first.join("summary.json")).expect("read first summary");
    let error = run(&options).expect_err("reject an existing default output directory");
    assert!(
        matches!(error, EvalError::Invalid(message) if message.contains("already exists")
            && message.contains(first.file_name().expect("directory name").to_str().expect("UTF-8 name")))
    );
    assert_eq!(
        fs::read(first.join("summary.json")).expect("read preserved summary"),
        summary
    );
}
