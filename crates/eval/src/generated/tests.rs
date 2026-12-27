#![allow(clippy::expect_used)]

use std::fs;

use serde_json::{Value, json};
use tempfile::tempdir;

use crate::scip::tests::{bytes_field, document, occurrence};

use super::{Repository, TruthOptions, build_truth, derive};
use crate::{CorpusOptions, EvalError};

const SYMBOL_PREFIX: &str = "rust-analyzer cargo bytes 1.12.2 ";

#[test]
fn derives_targets_from_descriptors_and_counts_exclusions() {
    let directory = tempdir().expect("create checkout");
    let checkout = directory
        .path()
        .canonicalize()
        .expect("canonical checkout path");
    fs::write(checkout.join("lib.rs"), "abcdefghijklmno").expect("write pinned source");
    fs::write(checkout.join("unicode.rs"), "éabc").expect("write Unicode source");
    let samples = [
        ("bytes/impl#[Bytes][`From<Box<[u8]>>`]from().", 1),
        ("bytes/impl#[`Bytes<T>`]from().", 1),
        ("bytes/Outer#Inner#method().", 1),
        ("bytes/path/top_level.", 1),
        ("bytes/path/mac!", 1),
        ("bytes/path/`non-name`.", 1),
        ("bytes/path/impl#", 1),
        ("bytes/path/OnlyNamespace/", 1),
        ("bytes/path/ignored_reference.", 8),
        ("incomplete(", 1),
    ];
    let mut occurrences: Vec<_> = samples
        .iter()
        .enumerate()
        .map(|(index, (suffix, roles))| {
            let start = u32::try_from(index).expect("small fixture");
            occurrence(
                &[0, start, start + 1],
                &format!("{SYMBOL_PREFIX}{suffix}"),
                *roles,
                true,
            )
        })
        .collect();
    occurrences.push(occurrences[0].clone());
    occurrences.push(occurrence(&[0, 10, 11], "local 3", 1, false));
    occurrences.push(occurrence(
        &[0, 1],
        &format!("{SYMBOL_PREFIX}invalid_range."),
        1,
        true,
    ));

    let mut index = Vec::new();
    for document in [
        document("lib.rs", 1, &occurrences),
        document(
            "unicode.rs",
            0,
            &[occurrence(
                &[0, 2, 3],
                &format!("{SYMBOL_PREFIX}ambiguous."),
                1,
                true,
            )],
        ),
        document(
            "missing.rs",
            1,
            &[
                occurrence(&[0, 0, 1], &format!("{SYMBOL_PREFIX}missing."), 1, true),
                occurrence(
                    &[0, 1, 2],
                    &format!("{SYMBOL_PREFIX}also_missing."),
                    1,
                    true,
                ),
            ],
        ),
    ] {
        bytes_field(2, &document, &mut index);
    }
    let repo: Repository = toml::from_str(
        r#"
id = "test"
url = "https://example.com/test"
sha = "0123456789012345678901234567890123456789"
language = "rust"
loc_band = "10k"
license = "MIT"
"#,
    )
    .expect("parse fixture repo");

    let (queries, metadata) = derive(&repo, &checkout, &index, "rust-analyzer", "1.100", 42, 25)
        .expect("derive truth without running an indexer");
    let targets: Vec<_> = queries.iter().map(|query| query.target()).collect();
    let mut expected = vec!["Bytes.from", "Inner.method", "top_level", "mac"];
    expected.sort_by_key(|target| {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&42u64.to_le_bytes());
        hasher.update(b"test\0");
        hasher.update(target.as_bytes());
        *hasher.finalize().as_bytes()
    });
    assert_eq!(targets, expected);

    for (index, query) in queries.iter().enumerate() {
        query
            .validate()
            .expect("generated query follows public input contract");
        assert_eq!(query.id, format!("test-def-{:03}", index + 1));
    }
    let multiple = queries
        .iter()
        .find(|query| query.target() == "Bytes.from")
        .expect("grouped target");
    let labels: Vec<_> = multiple
        .relevant
        .iter()
        .map(|label| {
            (
                label.path.as_str(),
                label.start_byte,
                label.end_byte,
                label.grade,
            )
        })
        .collect();
    assert_eq!(
        labels,
        [
            ("lib.rs", Some(0), Some(1), 2),
            ("lib.rs", Some(1), Some(2), 2)
        ]
    );
    assert_eq!(multiple.tags, ["generated", "scip", "multiple-definitions"]);
    let query = serde_json::to_value(multiple).expect("serialize query");
    assert_eq!(
        query["truth"],
        json!({"source":"static:rust-analyzer","author":"rust-analyzer 1.100","adjudicated":false})
    );

    let metadata: Value = serde_json::to_value(metadata).expect("serialize metadata");
    assert_eq!(metadata["definitions_seen"], 15);
    assert_eq!(metadata["candidates"], 4);
    assert_eq!(metadata["sampled"], 4);
    assert_eq!(
        metadata["scip_blake3"],
        blake3::hash(&index).to_hex().as_str()
    );
    for (reason, count) in [
        ("local", 1),
        ("descriptor_kind", 1),
        ("non_identifier", 2),
        ("invalid_symbol", 1),
        ("invalid_range", 1),
        ("ambiguous_encoding", 1),
        ("missing_file", 2),
    ] {
        assert_eq!(metadata["excluded"][reason], count, "{reason}");
    }
}

fn options(trust_tool: bool, per_repo: usize) -> TruthOptions {
    TruthOptions {
        corpus: CorpusOptions::default(),
        allow_network: true,
        trust_tool,
        per_repo,
        seed: 42,
    }
}

#[test]
fn truth_build_refuses_without_tool_trust() {
    let root = tempdir().expect("create root");
    let result = build_truth(root.path(), &options(false, 25));
    assert!(matches!(result, Err(EvalError::TrustRequired)));
}

#[test]
fn truth_build_rejects_per_repo_outside_one_to_two_hundred() {
    let root = tempdir().expect("create root");
    for per_repo in [0, 201] {
        let result = build_truth(root.path(), &options(true, per_repo));
        assert!(
            matches!(&result, Err(EvalError::Invalid(message)) if message.contains("--per-repo")),
            "{per_repo}"
        );
    }
}
