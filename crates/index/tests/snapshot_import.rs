#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use proptest::{prelude::*, test_runner::RngSeed};
use rhumbly_core::{ByteRange, Certainty, ContentHash, RelativePath, RepoId, Revision, SymbolKind};
use rhumbly_index::snapshot_import::{
    ImportError, SNAPSHOT_SCHEMA_VERSION, SnapshotEdgeRecord, SnapshotFileRecord, SnapshotHeader,
    SnapshotImportLimits, SnapshotRecord, SnapshotSymbolRecord, import_snapshot_jsonl,
};
use std::{
    collections::BTreeMap,
    io::{self, Read},
};

fn repo_id(name: &str) -> RepoId {
    RepoId::new(name).expect("repo id")
}

fn sample_hash(byte: u8) -> ContentHash {
    ContentHash::new([byte; 32])
}

fn valid_header_json(repo: &str) -> String {
    let mut extractors = BTreeMap::new();
    extractors.insert("rust-ts".to_owned(), "0.1.0".to_owned());
    let header = SnapshotRecord::Header(SnapshotHeader {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        repo_id: repo_id(repo),
        revision: Some(Revision::new("a".repeat(40)).expect("revision")),
        generation: 7,
        extractor_versions: extractors,
    });
    serde_json::to_string(&header).expect("serialize header")
}

#[test]
fn valid_snapshot_imports_and_sorts_deterministically() {
    let file_b = SnapshotRecord::File(SnapshotFileRecord {
        path: RelativePath::new("src/z.rs").expect("path"),
        file_hash: sample_hash(0x22),
        size: 120,
    });
    let file_a = SnapshotRecord::File(SnapshotFileRecord {
        path: RelativePath::new("src/a.rs").expect("path"),
        file_hash: sample_hash(0x11),
        size: 64,
    });
    let sym = SnapshotRecord::Symbol(SnapshotSymbolRecord {
        path: RelativePath::new("src/a.rs").expect("path"),
        file_hash: sample_hash(0x11),
        byte_range: ByteRange::new(10, 42).expect("range"),
        qualified_name: "crate::run".to_owned(),
        kind: SymbolKind::Function,
        extractor: "rust-ts".to_owned(),
        certainty: Certainty::Explicit,
    });
    let edge = SnapshotRecord::Edge(SnapshotEdgeRecord {
        source_path: RelativePath::new("src/z.rs").expect("path"),
        target_path: RelativePath::new("src/a.rs").expect("path"),
        byte_range: ByteRange::new(20, 30).expect("range"),
        kind: "call".to_owned(),
        extractor: "rust-ts".to_owned(),
        certainty: Certainty::Candidate,
    });

    let input = [
        valid_header_json("rhumbly-core"),
        serde_json::to_string(&file_b).expect("file b"),
        serde_json::to_string(&edge).expect("edge"),
        serde_json::to_string(&sym).expect("sym"),
        serde_json::to_string(&file_a).expect("file a"),
    ]
    .join("\n")
        + "\n";

    let snapshot = import_snapshot_jsonl(
        input.as_bytes(),
        &repo_id("rhumbly-core"),
        &SnapshotImportLimits::default(),
    )
    .expect("valid snapshot");

    assert_eq!(snapshot.header.repo_id, repo_id("rhumbly-core"));
    assert_eq!(snapshot.header.generation, 7);
    assert_eq!(snapshot.counts.files, 2);
    assert_eq!(snapshot.counts.symbols, 1);
    assert_eq!(snapshot.counts.edges, 1);
    assert_eq!(snapshot.counts.total, 4);
    assert_eq!(snapshot.certainty_counts.explicit, 1);
    assert_eq!(snapshot.certainty_counts.candidate, 1);
    assert_eq!(snapshot.certainty_counts.verified_static, 0);
    assert_eq!(snapshot.files[0].path.as_str(), "src/a.rs");
    assert_eq!(snapshot.files[1].path.as_str(), "src/z.rs");
}

#[test]
fn rejects_mismatched_repo_scope_and_header_errors() {
    let wrong_scope = format!("{}\n", valid_header_json("other-repo"));
    assert!(matches!(
        import_snapshot_jsonl(
            wrong_scope.as_bytes(),
            &repo_id("expected-repo"),
            &SnapshotImportLimits::default(),
        ),
        Err(ImportError::RepoScopeMismatch { .. })
    ));

    assert!(matches!(
        import_snapshot_jsonl(
            b"".as_slice(),
            &repo_id("expected-repo"),
            &SnapshotImportLimits::default(),
        ),
        Err(ImportError::MissingHeader)
    ));

    let file_before_header = format!(
        r#"{{"type":"file","path":"src/lib.rs","file_hash":"{}","size":1}}"#,
        "aa".repeat(32)
    );
    assert!(matches!(
        import_snapshot_jsonl(
            file_before_header.as_bytes(),
            &repo_id("expected-repo"),
            &SnapshotImportLimits::default(),
        ),
        Err(ImportError::MissingHeader)
    ));

    let duplicate_header = format!(
        "{}\n{}\n",
        valid_header_json("expected-repo"),
        valid_header_json("expected-repo")
    );
    assert!(matches!(
        import_snapshot_jsonl(
            duplicate_header.as_bytes(),
            &repo_id("expected-repo"),
            &SnapshotImportLimits::default(),
        ),
        Err(ImportError::DuplicateHeader { line: 2 })
    ));
}

#[test]
fn rejects_invalid_paths_ranges_certainty_schema_and_unknown_fields() {
    let header = valid_header_json("repo");
    let hash = "11".repeat(32);

    let cases = [
        // Unsupported schema_version
        r#"{"type":"header","schema_version":2,"repo_id":"repo","revision":null,"generation":1,"extractor_versions":{}}"#.to_owned(),
        // Unknown JSON field on header
        r#"{"type":"header","schema_version":1,"repo_id":"repo","revision":null,"generation":1,"extractor_versions":{},"extra":1}"#.to_owned(),
        // Unknown JSON field on file
        format!(r#"{header}
{{"type":"file","path":"a.rs","file_hash":"{hash}","size":1,"extra":true}}"#),
        // Path traversal ..
        format!(r#"{header}
{{"type":"file","path":"../secret.rs","file_hash":"{hash}","size":1}}"#),
        // Absolute path
        format!(r#"{header}
{{"type":"file","path":"/etc/passwd","file_hash":"{hash}","size":1}}"#),
        // Windows drive and backslash
        format!(r#"{header}
{{"type":"file","path":"C:\\src\\lib.rs","file_hash":"{hash}","size":1}}"#),
        format!(r#"{header}
{{"type":"file","path":"C:foo.rs","file_hash":"{hash}","size":1}}"#),
        // NUL byte in path
        format!(r#"{header}
{{"type":"file","path":"src/a\u0000b.rs","file_hash":"{hash}","size":1}}"#),
        // Invalid ByteRange (start > end)
        format!(r#"{header}
{{"type":"symbol","path":"src/a.rs","file_hash":"{hash}","byte_range":{{"start":20,"end":10}},"qualified_name":"a","kind":"function","extractor":"ts","certainty":"explicit"}}"#),
        // Unknown certainty
        format!(r#"{header}
{{"type":"edge","source_path":"src/a.rs","target_path":"src/b.rs","byte_range":{{"start":0,"end":5}},"kind":"call","extractor":"ts","certainty":"guessed"}}"#),
        // Trailing garbage on line
        format!(r#"{header} trailing"#),
    ];

    for case in cases {
        let result = import_snapshot_jsonl(
            case.as_bytes(),
            &repo_id("repo"),
            &SnapshotImportLimits::default(),
        );
        assert!(result.is_err(), "expected rejection for:\n{case}");
    }
}

struct FailingOnOverread {
    chunk: Vec<u8>,
    reads: usize,
    max_reads: usize,
}

impl Read for FailingOnOverread {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        assert!(
            self.reads <= self.max_reads,
            "reader pulled too many chunks before enforcing limit"
        );
        let len = buf.len().min(self.chunk.len());
        buf[..len].copy_from_slice(&self.chunk[..len]);
        Ok(len)
    }
}

#[test]
fn enforces_line_input_and_record_bounds_before_full_allocation() {
    let limits = SnapshotImportLimits {
        max_input_bytes: 256,
        max_records: 2,
        max_line_bytes: 64,
    };

    let long_line = "a".repeat(65);
    assert!(matches!(
        import_snapshot_jsonl(long_line.as_bytes(), &repo_id("repo"), &limits),
        Err(ImportError::LineTooLarge { line: 1, limit: 64 })
    ));

    // Infinite stream without newlines must abort on the very first read buffer.
    let endless = FailingOnOverread {
        chunk: vec![b'x'; 8192],
        reads: 0,
        max_reads: 1,
    };
    assert!(matches!(
        import_snapshot_jsonl(endless, &repo_id("repo"), &limits),
        Err(ImportError::InputTooLarge { limit: 256 })
    ));

    // Record limit enforcement.
    let tight_records = SnapshotImportLimits {
        max_input_bytes: 64 * 1024,
        max_records: 1,
        max_line_bytes: 4096,
    };
    let two_records = format!(
        "{}\n{{\"type\":\"file\",\"path\":\"a.rs\",\"file_hash\":\"{}\",\"size\":1}}\n",
        valid_header_json("repo"),
        "aa".repeat(32)
    );
    assert!(matches!(
        import_snapshot_jsonl(two_records.as_bytes(), &repo_id("repo"), &tight_records),
        Err(ImportError::TooManyRecords { max: 1 })
    ));
}

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: RngSeed::Fixed(7),
        ..ProptestConfig::default()
    })]

    #[test]
    fn arbitrary_bytes_never_panic_and_respect_bounds(bytes in proptest::collection::vec(any::<u8>(), 0..4096)) {
        let limits = SnapshotImportLimits {
            max_input_bytes: 1024,
            max_records: 16,
            max_line_bytes: 256,
        };
        let result = import_snapshot_jsonl(bytes.as_slice(), &repo_id("fuzz-repo"), &limits);
        if let Ok(snapshot) = result {
            prop_assert!(snapshot.counts.total < limits.max_records);
            prop_assert_eq!(snapshot.header.repo_id, repo_id("fuzz-repo"));
        }
    }
}
