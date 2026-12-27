#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{collections::HashSet, fs, path::Path, time::Duration};

use rhumbly_core::{
    ByteRange, ContentHash, ExtractedSymbol, Extraction, ExtractionStatus, Freshness, Language,
    RelativePath, SymbolKind,
};
use rhumbly_index::{current_extractor_ids, init};
use rhumbly_search::{
    BudgetFormat, SearchError,
    symbols::{SymbolRequest, find_symbols},
};
use rhumbly_store::{CachedExtraction, ExtractionOutcome, FileRecord, FileState, Store};
use tempfile::tempdir;

fn file(root: &Path, path: &str, bytes: &[u8]) -> FileRecord {
    fs::write(root.join(path), bytes).expect("write source");
    FileRecord {
        path: RelativePath::new(path).expect("relative file path"),
        size: u64::try_from(bytes.len()).expect("fixture length"),
        mtime_ns: 0,
        content_hash: Some(ContentHash::new(*blake3::hash(bytes).as_bytes())),
        file_state: FileState::Hashed,
    }
}

fn request(strict: bool) -> SymbolRequest {
    SymbolRequest {
        query: "needle".to_owned(),
        kinds: Vec::new(),
        language: Some(Language::Rust),
        ignore_case: false,
        limit: 10,
        budget_bytes: 16_384,
        format: BudgetFormat::Json,
        strict,
        timeout: Duration::from_secs(30),
    }
}

fn extracted(file: &FileRecord, bytes: &[u8], extractor: &str) -> CachedExtraction {
    CachedExtraction::new(
        file.content_hash.expect("source digest"),
        extractor.to_owned(),
        Language::Rust,
        bytes.len(),
        ExtractionOutcome::Ok(Extraction {
            status: ExtractionStatus::Ok,
            error_nodes: 0,
            skipped_symbols: 0,
            skipped_references: 0,
            dynamic_calls: 0,
            unsupported_calls: 0,
            references: Vec::new(),
            imports: Vec::new(),
            import_names: Vec::new(),
            import_names_complete: false,
            symbols: vec![ExtractedSymbol {
                bases: Vec::new(),
                extension_receiver: None,
                value_type: None,
                param_min: None,
                param_max: None,
                type_arity: None,
                name: "needle".to_owned(),
                container: None,
                kind: SymbolKind::Function,
                range: ByteRange::new(0, file.size).expect("definition range"),
                name_range: ByteRange::new(3, 9).expect("identifier range"),
                parent: None,
            }],
        }),
    )
}

#[test]
fn grounding_skips_a_bad_cached_name_and_returns_the_valid_definition() {
    let repo = tempdir().expect("create workspace");
    let root = repo.path();
    let index = init(root).expect("initialize index");
    let mut store = Store::open(&index.index_db).expect("open index");
    let extractor_ids = current_extractor_ids();
    let extractor = extractor_ids
        .iter()
        .copied()
        .find(|id| id.contains("rust"))
        .expect("current Rust extractor");
    let bad_bytes = b"fn bogus_() {}";
    let ok_bytes = b"fn needle() {}";
    let bad = file(root, "bad.rs", bad_bytes);
    let ok = file(root, "ok.rs", ok_bytes);
    let extractions = [
        extracted(&bad, bad_bytes, extractor),
        extracted(&ok, ok_bytes, extractor),
    ];
    store
        .publish_with_extractions(
            None,
            [bad, ok],
            &extractions,
            &HashSet::new(),
            &extractor_ids,
        )
        .expect("publish cached rows");
    drop(store);

    let report = find_symbols(root, &request(false)).expect("return remaining valid definitions");

    assert_eq!(report.skipped.invalid_index_entries, 1);
    assert_eq!(report.results.len(), 1);
    assert_eq!(report.results[0].path.as_str(), "ok.rs");
}

#[test]
fn file_only_generation_is_partial_and_strict_symbol_lookup_refuses_it() {
    let repo = tempdir().expect("create workspace");
    let root = repo.path();
    let index = init(root).expect("initialize index");
    let mut store = Store::open(&index.index_db).expect("open index");
    store
        .publish_generation(None, [file(root, "source.rs", b"fn needle() {}")])
        .expect("publish files without structural extractions");
    drop(store);

    let report = find_symbols(root, &request(false)).expect("get coverage report");
    assert_eq!(report.freshness, Freshness::Partial);
    assert_eq!(report.coverage[&Language::Rust].files, 1);
    assert_eq!(report.coverage[&Language::Rust].extracted, 0);
    assert!(
        matches!(
            find_symbols(root, &request(true)),
            Err(SearchError::MissingExtractions(1))
        ),
        "strict lookup must reject an unextracted published source",
    );
}
