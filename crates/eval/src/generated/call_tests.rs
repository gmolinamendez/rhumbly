#![allow(clippy::expect_used)]

use std::fs;

use serde_json::{Value, json};
use tempfile::tempdir;

use crate::{
    Kind,
    scip::tests::{bytes_field, document, occurrence},
};

use super::{Repository, derive};

const PREFIX: &str = "rust-analyzer cargo bytes 1.12.2 ";

fn repo() -> Repository {
    toml::from_str(
        r#"
id = "test"
url = "https://example.com/test"
sha = "0123456789012345678901234567890123456789"
language = "rust"
loc_band = "10k"
license = "MIT"
"#,
    )
    .expect("parse fixture repo")
}

fn symbol(suffix: &str) -> String {
    format!("{PREFIX}{suffix}")
}

#[test]
fn call_sites_are_non_definition_non_import_references_to_defined_methods() {
    let directory = tempdir().expect("create checkout");
    let checkout = directory.path().canonicalize().expect("canonical checkout");
    fs::write(checkout.join("lib.rs"), "abcdefghijklmnopqrstuvwxyz").expect("write source");
    let (run, other, field) = (
        symbol("bytes/Outer#run()."),
        symbol("bytes/Outer#other()."),
        symbol("bytes/Outer#field."),
    );
    let lib = [
        occurrence(&[0, 0, 1], &run, 1, true),
        occurrence(&[0, 1, 2], &other, 1, true),
        occurrence(&[0, 2, 3], &field, 1, true),
        occurrence(&[0, 4, 5], &run, 0, true),
        occurrence(&[0, 6, 8], &run, 8, true),
        occurrence(&[0, 9, 10], &run, 2, true),
        occurrence(&[0, 10, 11], &other, 0, true),
        occurrence(&[0, 12, 13], &field, 0, true),
        occurrence(&[0, 14, 15], &symbol("bytes/External#run()."), 0, true),
        occurrence(&[0, 16, 17], "local 1", 0, false),
        occurrence(&[0, 17, 18], &symbol("external/Outer#other()."), 0, true),
        occurrence(&[0, 18, 18], &run, 0, true),
        occurrence(&[0, 40, 41], &run, 0, true),
        occurrence(&[0, 20, 21], &symbol("bytes/Outer#`odd-name`()."), 0, true),
    ];
    let gone = [occurrence(&[0, 0, 1], &run, 0, true)];
    let mut index = Vec::new();
    for document in [document("lib.rs", 1, &lib), document("gone.rs", 1, &gone)] {
        bytes_field(2, &document, &mut index);
    }

    let repository = repo();
    let (queries, metadata) = derive(
        &repository,
        &checkout,
        &index,
        "rust-analyzer",
        "1.100",
        42,
        25,
    )
    .expect("derive call-site truth");

    let calls: Vec<_> = queries
        .iter()
        .filter(|query| query.kind == Kind::CallSites)
        .collect();
    let mut expected = ["Outer.other"];
    expected.sort_by_key(|target| {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&42u64.to_le_bytes());
        hasher.update(b"test\0calls\0");
        hasher.update(target.as_bytes());
        *hasher.finalize().as_bytes()
    });
    assert_eq!(
        calls.iter().map(|query| query.target()).collect::<Vec<_>>(),
        expected
    );
    for (ordinal, query) in calls.iter().enumerate() {
        query
            .validate()
            .expect("call-site query follows the input contract");
        assert_eq!(query.id, format!("test-calls-{:03}", ordinal + 1));
        assert_eq!(
            query.task,
            format!("Find the direct call sites of {}", query.target())
        );
        assert_eq!(query.tags, ["generated", "scip", "references-as-calls"]);
    }
    let other_query = serde_json::to_value(calls[0]).expect("serialize");
    assert_eq!(
        other_query["relevant"],
        json!([{"path": "lib.rs", "start_byte": 10, "end_byte": 11, "grade": 2}])
    );
    assert_eq!(other_query["kind"], "call_sites");
    assert_eq!(
        other_query["truth"],
        json!({"source":"static:rust-analyzer","author":"rust-analyzer 1.100","adjudicated":false})
    );

    let metadata: Value = serde_json::to_value(metadata).expect("serialize metadata");
    // Outer.run has excluded sites, so the whole target is dropped rather than scored partially.
    assert_eq!(metadata["call_candidates"], 1);
    assert_eq!(metadata["call_sampled"], 1);
    assert_eq!(metadata["excluded"]["call_partial_target"], 1);
    for (reason, count) in [("call_missing_file", 1), ("call_invalid_range", 2)] {
        assert_eq!(metadata["excluded"][reason], count, "{reason}");
    }
}

#[test]
fn a_method_with_more_than_one_hundred_sites_is_excluded() {
    let directory = tempdir().expect("create checkout");
    let checkout = directory.path().canonicalize().expect("canonical checkout");
    fs::write(checkout.join("lib.rs"), "x".repeat(300)).expect("write source");
    let busy = symbol("bytes/busy().");
    let mut occurrences = vec![occurrence(&[0, 0, 1], &busy, 1, true)];
    for column in 1..=101 {
        occurrences.push(occurrence(&[0, column, column + 1], &busy, 0, true));
    }
    let mut index = Vec::new();
    bytes_field(2, &document("lib.rs", 1, &occurrences), &mut index);

    let repository = repo();
    let (queries, metadata) = derive(
        &repository,
        &checkout,
        &index,
        "rust-analyzer",
        "1.100",
        42,
        25,
    )
    .expect("derive call-site truth");

    assert!(queries.iter().all(|query| query.kind != Kind::CallSites));
    let metadata: Value = serde_json::to_value(metadata).expect("serialize metadata");
    assert_eq!(metadata["call_candidates"], 0);
    assert_eq!(metadata["excluded"]["too_many_call_sites"], 1);
}
