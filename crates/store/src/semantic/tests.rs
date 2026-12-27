use super::*;
use crate::Store;
use rhumbly_core::{Certainty, ContentHash, ExtractionStatus, RelativePath, Revision};
use std::time::Duration;
use tempfile::tempdir;

mod validation;

fn hash(byte: u8) -> [u8; 32] {
    [byte; 32]
}

fn sample_input(extractor: &str) -> SemanticIndexInput {
    SemanticIndexInput {
        extractor: extractor.to_owned(),
        tool_name: Some("rust-analyzer".to_owned()),
        tool_version: Some("1.100.0".to_owned()),
        revision: Some(
            Revision::new("0123456789abcdef0123456789abcdef01234567").expect("valid revision"),
        ),
        status: ExtractionStatus::Ok,
        skipped_count: 2,
        symbols: vec![
            SemanticSymbolInput {
                scip_symbol: "rust-analyzer cargo pkg 1.0 Foo#bar().".to_owned(),
                file_hash: hash(1),
                start_byte: 10,
                end_byte: 25,
            },
            SemanticSymbolInput {
                scip_symbol: "rust-analyzer cargo pkg 1.0 Foo#bar().".to_owned(),
                file_hash: hash(1),
                start_byte: 10,
                end_byte: 25,
            },
        ],
        edges: vec![
            SemanticEdgeInput {
                source_file_hash: hash(2),
                source_start: 100,
                source_end: 108,
                source_symbol: Some("rust-analyzer cargo pkg 1.0 Caller#run().".to_owned()),
                target_symbol: "rust-analyzer cargo pkg 1.0 Foo#bar().".to_owned(),
                target_file_hash: Some(hash(1)),
                target_start: Some(10),
                target_end: Some(25),
                kind: SemanticEdgeKind::Call,
                certainty: Certainty::VerifiedStatic,
            },
            SemanticEdgeInput {
                source_file_hash: hash(2),
                source_start: 112,
                source_end: 120,
                source_symbol: None,
                target_symbol: "rust-analyzer cargo std 1.0 External#fn().".to_owned(),
                target_file_hash: None,
                target_start: None,
                target_end: None,
                kind: SemanticEdgeKind::Reference,
                certainty: Certainty::Inferred,
            },
            SemanticEdgeInput {
                source_file_hash: hash(3),
                source_start: 20,
                source_end: 30,
                source_symbol: Some("rust-analyzer cargo pkg 1.0 Impl#bar().".to_owned()),
                target_symbol: "rust-analyzer cargo pkg 1.0 Trait#bar().".to_owned(),
                target_file_hash: Some(hash(1)),
                target_start: Some(40),
                target_end: Some(50),
                kind: SemanticEdgeKind::Implementation,
                certainty: Certainty::Explicit,
            },
        ],
    }
}

fn publish_semantic_files(store: &mut Store) -> Result<(), StoreError> {
    let files = [1, 2, 3].map(|byte| crate::FileRecord {
        path: RelativePath::new(format!("src/{byte}.rs")).expect("valid fixture path"),
        size: 256,
        mtime_ns: 1,
        content_hash: Some(ContentHash::new(hash(byte))),
        file_state: crate::FileState::Hashed,
    });
    store.publish_generation(None, files)?;
    Ok(())
}

#[test]
fn replace_inserts_deduplicates_symbols_and_replaces_existing_extractor() -> Result<(), StoreError>
{
    let dir = tempdir().expect("create tempdir");
    let mut store = Store::open(&dir.path().join("index.sqlite"))?;
    publish_semantic_files(&mut store)?;

    let first = store.replace_semantic_index(&sample_input("scip:rust"))?;
    assert!(!first.replaced);
    assert_eq!(first.symbol_names, 5);
    assert_eq!(first.symbols, 1);
    assert_eq!(first.edges, 3);

    let other = store.replace_semantic_index(&sample_input("scip:csharp"))?;
    assert!(!other.replaced);

    let mut updated = sample_input("scip:rust");
    updated.status = ExtractionStatus::Partial;
    updated.edges.truncate(1);
    let second = store.replace_semantic_index(&updated)?;
    assert!(second.replaced);
    assert_ne!(second.index_id, first.index_id);
    assert_eq!(second.symbol_names, 2);
    assert_eq!(second.symbols, 1);
    assert_eq!(second.edges, 1);

    let summaries = store.semantic_index_summaries()?;
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].extractor, "scip:csharp");
    assert_eq!(summaries[0].edge_count, 3);
    assert_eq!(summaries[1].extractor, "scip:rust");
    assert_eq!(summaries[1].status, ExtractionStatus::Partial);
    assert_eq!(summaries[1].symbol_name_count, 2);
    assert_eq!(summaries[1].symbol_count, 1);
    assert_eq!(summaries[1].edge_count, 1);
    Ok(())
}

#[test]
fn queries_edges_by_target_and_source_on_store_and_call_snapshot() -> Result<(), StoreError> {
    let dir = tempdir().expect("create tempdir");
    let mut store = Store::open(&dir.path().join("index.sqlite"))?;
    publish_semantic_files(&mut store)?;
    store.replace_semantic_index(&sample_input("scip:rust"))?;

    let inbound = store.semantic_edges_to_target(hash(1), 0, 30, 10)?;
    assert_eq!(inbound.len(), 1);
    assert_eq!(inbound[0].source_file_hash, hash(2));
    assert_eq!((inbound[0].source_start, inbound[0].source_end), (100, 108));
    assert!(inbound[0].source_symbol_id.is_some());
    assert_eq!(inbound[0].kind, SemanticEdgeKind::Call);
    assert_eq!(inbound[0].certainty, Certainty::VerifiedStatic);
    assert_eq!(inbound[0].extractor, "scip:rust");

    let outbound = store.semantic_edges_from_source(hash(2), 90, 130, 10)?;
    assert_eq!(outbound.len(), 2);
    assert_eq!(outbound[0].kind, SemanticEdgeKind::Call);
    assert_eq!(outbound[1].kind, SemanticEdgeKind::Reference);
    assert_eq!(outbound[1].source_symbol_id, None);
    assert_eq!(outbound[1].target_file_hash, None);

    assert!(
        store
            .semantic_edges_from_source(hash(2), 90, 130, 0)?
            .is_empty()
    );

    let snapshot_edges = store
        .read_calls(&[], Duration::from_secs(5), |snapshot| {
            let to = snapshot.semantic_edges_to_target(hash(1), 0, 60, 10)?;
            let from = snapshot.semantic_edges_from_source(hash(2), 90, 130, 10)?;
            let summaries = snapshot.semantic_index_summaries()?;
            Ok((to, from, summaries))
        })?
        .expect("published snapshot");
    assert_eq!(snapshot_edges.0.len(), 2);
    assert_eq!(snapshot_edges.1.len(), 2);
    assert_eq!(snapshot_edges.2.len(), 1);
    Ok(())
}

#[test]
fn semantic_reads_exclude_edges_and_symbols_outside_published_files() -> Result<(), StoreError> {
    let dir = tempdir().expect("create tempdir");
    let mut store = Store::open(&dir.path().join("index.sqlite"))?;
    let target = crate::FileRecord {
        path: RelativePath::new("src/target.rs")?,
        size: 256,
        mtime_ns: 1,
        content_hash: Some(ContentHash::new(hash(1))),
        file_state: crate::FileState::Hashed,
    };
    store.publish_generation(None, [target])?;
    store.replace_semantic_index(&sample_input("scip:rust"))?;

    assert!(
        store
            .semantic_edges_to_target(hash(1), 0, 30, 10)?
            .is_empty()
    );
    assert!(
        store
            .semantic_edges_from_source(hash(2), 90, 130, 10)?
            .is_empty()
    );
    let summaries = store.semantic_index_summaries()?;
    assert_eq!(summaries[0].symbol_count, 1);
    assert_eq!(summaries[0].edge_count, 0);

    let unrelated = crate::FileRecord {
        path: RelativePath::new("src/unrelated.rs")?,
        size: 256,
        mtime_ns: 2,
        content_hash: Some(ContentHash::new(hash(4))),
        file_state: crate::FileState::Hashed,
    };
    store.publish_generation(None, [unrelated])?;
    store.replace_semantic_index(&sample_input("scip:rust"))?;
    let (edges, ids, summaries) = store
        .read_calls(&[], Duration::from_secs(5), |snapshot| {
            Ok((
                snapshot.semantic_edges_from_source(hash(2), 90, 130, 10)?,
                snapshot.semantic_index_ids()?,
                snapshot.semantic_index_summaries()?,
            ))
        })?
        .expect("published snapshot");
    assert!(edges.is_empty());
    assert_eq!(ids.len(), 1);
    assert!(summaries.is_empty());
    Ok(())
}
