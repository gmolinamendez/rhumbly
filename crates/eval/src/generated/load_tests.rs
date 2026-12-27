#![allow(clippy::expect_used)]

use std::{collections::BTreeSet, fs, path::Path};

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

use super::{Repository, load};

const SHA: &str = "0123456789012345678901234567890123456789";

fn repo() -> Repository {
    toml::from_str(&format!(
        r#"
id = "test"
url = "https://example.com/test"
sha = "{SHA}"
language = "rust"
loc_band = "10k"
license = "MIT"
"#
    ))
    .expect("parse fixture repo")
}

fn query(id: &str) -> Value {
    json!({
        "schema": "rhumbly.eval.query.v1",
        "id": id, "suite": "dev", "repo": "test",
        "task": "Locate the definition of sample", "kind": "definition", "target": "sample",
        "relevant": [{ "path": "lib.rs", "start_byte": 7, "end_byte": 13, "grade": 2 }],
        "truth": { "source": "static:rust-analyzer", "author": "test", "adjudicated": false },
        "tags": ["generated", "scip"]
    })
}

fn meta(text: &str, count: usize) -> Value {
    json!({
        "schema": "rhumbly.eval.generated_truth.v1", "repo": "test", "sha": SHA,
        "queries_blake3": blake3::hash(text.as_bytes()).to_hex().as_str(),
        "query_count": count,
    })
}

fn write(root: &Path, queries: &[Value], meta: impl FnOnce(&str) -> Value) {
    let directory = root.join("eval/queries/dev-generated");
    fs::create_dir_all(&directory).expect("create generated directory");
    let text: String = queries.iter().map(|query| format!("{query}\n")).collect();
    fs::write(directory.join("test.jsonl"), &text).expect("write queries");
    fs::write(directory.join("test.meta.json"), meta(&text).to_string()).expect("write metadata");
}

fn load_from(root: &TempDir) -> Result<usize, String> {
    let root = root.path().canonicalize().expect("canonical root");
    load(&root, &repo(), &mut BTreeSet::new())
        .map(|loaded| loaded.map_or(0, |loaded| loaded.queries.len()))
        .map_err(|error| error.to_string())
}

fn matching(queries: &[Value]) -> impl FnOnce(&str) -> Value {
    let count = queries.len();
    move |text| meta(text, count)
}

#[test]
fn accepts_a_pinned_matching_query_file() {
    let root = tempdir().expect("create root");
    let queries = [query("test-def-001")];
    write(root.path(), &queries, matching(&queries));
    assert_eq!(load_from(&root), Ok(1));
}

#[test]
fn rejects_metadata_pinned_to_another_repository_or_revision() {
    for (field, value) in [("sha", "f".repeat(40)), ("repo", "other".into())] {
        let root = tempdir().expect("create root");
        let queries = [query("test-def-001")];
        write(root.path(), &queries, |text| {
            let mut pinned = meta(text, 1);
            pinned[field] = value.clone().into();
            pinned
        });
        let error = load_from(&root).expect_err(field);
        assert!(error.contains("pin does not match"), "{field}: {error}");
    }
}

#[test]
fn rejects_ids_without_the_repository_prefix_and_duplicate_ids() {
    for queries in [
        vec![query("other-def-001")],
        vec![query("test-def-001"), query("test-def-001")],
    ] {
        let root = tempdir().expect("create root");
        write(root.path(), &queries, matching(&queries));
        let error = load_from(&root).expect_err("invalid ids are refused");
        assert!(error.contains("unique development query"), "{error}");
    }
}

#[test]
fn rejects_edited_query_files() {
    let root = tempdir().expect("create root");
    let queries = [query("test-def-001"), query("test-def-002")];
    write(root.path(), &queries, |text| meta(text, 2));
    let path = root.path().join("eval/queries/dev-generated/test.jsonl");
    let mut text = fs::read_to_string(&path).expect("read queries");
    text = text.replace("sample", "sampled");
    fs::write(&path, text).expect("edit queries");
    assert!(
        load_from(&root)
            .expect_err("digest mismatch")
            .contains("digest")
    );

    let root = tempdir().expect("create root");
    write(root.path(), &queries, |text| meta(text, 3));
    assert!(
        load_from(&root)
            .expect_err("count mismatch")
            .contains("count")
    );
}
