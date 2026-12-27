use super::{git, pinned_checkout, read_json, rhumbly, write_manifest};
use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::json;
use std::{fs, path::Path, time::Duration};
use tempfile::tempdir;

#[test]
fn corpus_fetch_requires_network_consent_before_creating_cache() {
    let root = tempdir().expect("create evaluation root");
    write_manifest(root.path(), "0123456789012345678901234567890123456789");
    let cache = root.path().join("uncreated-cache");

    rhumbly(root.path(), &["corpus", "fetch"])
        .arg("--cache")
        .arg(&cache)
        .assert()
        .failure()
        .stderr(predicate::str::contains("--allow-network"));

    assert!(!cache.exists());
}

#[test]
fn corpus_run_scores_the_generated_query_from_a_clean_pinned_checkout() {
    let root = tempdir().expect("create evaluation root");
    let (cache, checkout, sha) = pinned_checkout(root.path());
    write_generated_queries(root.path(), &sha);

    let output = root.path().join("reports");
    let rg_available = Command::new("rg")
        .arg("--version")
        .timeout(Duration::from_secs(2))
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout.starts_with(b"ripgrep "));
    let tools = if rg_available {
        "rhumbly,ripgrep"
    } else {
        "rhumbly"
    };
    rhumbly(
        root.path(),
        &[
            "run", "--suite", "dev", "--corpus", "--repo", "tiny", "--tools", tools,
        ],
    )
    .arg("--cache")
    .arg(&cache)
    .arg("--out")
    .arg(&output)
    .assert()
    .success();

    let summary = read_json(&output.join("summary.json"));
    assert_eq!(summary["index_times"][0]["warm"], false);
    let provenance = read_json(&output.join("corpus.json"));
    assert_eq!(provenance["repos"][0]["id"], "tiny");
    assert_eq!(provenance["repos"][0]["sha"], sha);
    assert_eq!(provenance["repos"][0]["status"], "scored");
    assert_eq!(provenance["repos"][0]["meta"]["tool_version"], "test");
    for tool in tools.split(',') {
        let raw_directory = output.join("raw").join(tool);
        let report = read_json(&raw_directory.join("tiny-def-001.json"));
        assert_eq!(report["status"], "ok", "{tool}");
        assert_eq!(report["output"]["spans"][0]["path"], "lib.rs", "{tool}");
        assert_eq!(
            fs::read_dir(raw_directory)
                .expect("list query reports")
                .count(),
            1
        );
    }
    assert_eq!(
        git(
            &checkout,
            &["status", "--porcelain", "--untracked-files=all"]
        ),
        ""
    );
}

#[test]
fn corpus_run_aborts_on_a_dirty_checkout() {
    let root = tempdir().expect("create evaluation root");
    let (cache, checkout, sha) = pinned_checkout(root.path());
    write_generated_queries(root.path(), &sha);
    fs::write(checkout.join("lib.rs"), "pub fn edited() {}\n").expect("dirty the checkout");

    rhumbly(
        root.path(),
        &["run", "--suite", "dev", "--corpus", "--repo", "tiny"],
    )
    .arg("--cache")
    .arg(&cache)
    .arg("--out")
    .arg(root.path().join("reports"))
    .assert()
    .failure()
    .stderr(predicate::str::contains("dirty"));
}

#[test]
fn run_without_corpus_rejects_corpus_selection() {
    let root = tempdir().expect("create evaluation root");
    for selection in [["--corpus-repo", "tiny"], ["--cache", "/absolute/cache"]] {
        rhumbly(root.path(), &["run", "--suite", "dev"])
            .args(selection)
            .assert()
            .failure()
            .stderr(predicate::str::contains("require --corpus"));
    }
}

fn write_generated_queries(root: &Path, sha: &str) {
    let directory = root.join("eval/queries/dev-generated");
    fs::create_dir_all(&directory).expect("create generated queries directory");
    fs::write(root.join("eval/queries/dev.jsonl"), "invalid fixture query")
        .expect("write fixture sentinel");
    let query = json!({
        "schema": "rhumbly.eval.query.v1",
        "id": "tiny-def-001", "suite": "dev", "repo": "tiny",
        "task": "Locate the definition of sample", "kind": "definition", "target": "sample",
        "relevant": [{ "path": "lib.rs", "start_byte": 7, "end_byte": 13, "grade": 2 }],
        "truth": { "source": "static:rust-analyzer", "author": "rust-analyzer test", "adjudicated": false },
        "tags": ["generated", "scip"]
    });
    let text = format!("{query}\n");
    fs::write(directory.join("tiny.jsonl"), &text).expect("write generated query");
    let metadata = json!({
        "queries_blake3": blake3::hash(text.as_bytes()).to_hex().as_str(), "query_count": 1,
        "schema": "rhumbly.eval.generated_truth.v1",
        "repo": "tiny", "sha": sha, "language": "rust", "tool": "rust-analyzer",
        "tool_version": "test", "scip_blake3": "a".repeat(64), "seed": 42, "per_repo": 25,
        "definitions_seen": 1, "candidates": 1, "sampled": 1, "excluded": {}
    });
    fs::write(directory.join("tiny.meta.json"), metadata.to_string())
        .expect("write generated metadata");
}
