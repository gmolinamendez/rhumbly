use super::*;
use rhumbly_core::{ExtractedReference, ReceiverKind, ReferenceKind};

#[test]
fn legacy_timeout_is_missing_coverage_and_can_be_replaced() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_definition(&mut store)?;
    store.connection.execute_batch(
        "DELETE FROM symbol; UPDATE extraction SET status = 'timeout', symbol_count = 0;",
    )?;
    assert!(store.existing_extractions()?.is_empty());

    let snapshot = store
        .find_symbols(&symbol_query(), 10, CURRENT_EXTRACTORS, QUERY_TIMEOUT)?
        .expect("published generation");
    let rust = &snapshot.coverage[&Language::Rust];
    assert_eq!((rust.files, rust.extracted, rust.failed), (1, 0, 0));

    publish_definition(&mut store)?;
    assert_eq!(store.existing_extractions()?.len(), 1);
    let snapshot = store
        .find_symbols(&symbol_query(), 10, CURRENT_EXTRACTORS, QUERY_TIMEOUT)?
        .expect("published generation");
    assert_eq!(snapshot.candidates.len(), 1);
    Ok(())
}

#[test]
fn corrupt_ranges_do_not_abort_candidate_lookup() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_definition(&mut store)?;
    store.connection.execute_batch(
        "PRAGMA ignore_check_constraints = ON;
         UPDATE symbol SET start_byte = -1;
         PRAGMA ignore_check_constraints = OFF;",
    )?;

    let snapshot = store
        .find_symbols(&symbol_query(), 10, CURRENT_EXTRACTORS, QUERY_TIMEOUT)?
        .expect("published generation");
    assert_eq!(snapshot.candidates.len(), 1);
    assert_eq!(snapshot.candidates[0].range, None);
    Ok(())
}

#[test]
fn kind_filter_is_applied_before_the_candidate_limit() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_definition(&mut store)?;
    store.connection.execute_batch(
        "INSERT INTO symbol (extraction_id, ordinal, parent_ordinal, kind, name, container,
                             start_byte, end_byte, name_start, name_end)
         SELECT extraction_id, 1, NULL, 'method', name, container, 1, end_byte, name_start, name_end
         FROM symbol;
         UPDATE extraction SET symbol_count = 2;",
    )?;

    let query = SymbolQuery {
        kinds: &[SymbolKind::Method],
        ..symbol_query()
    };
    let snapshot = store
        .find_symbols(&query, 1, CURRENT_EXTRACTORS, QUERY_TIMEOUT)?
        .expect("published generation");
    assert_eq!(snapshot.candidates.len(), 1);
    assert_eq!(snapshot.candidates[0].kind, SymbolKind::Method);
    Ok(())
}

#[test]
fn symbol_and_reference_limits_only_scan_current_generation() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let old_hash = [1; 32];
    let current_hash = [2; 32];
    publish_named_generation(&mut store, "source.rs", old_hash, true)?;
    let old_extraction = store.connection.query_row(
        "SELECT id FROM extraction WHERE content_id = (SELECT id FROM content WHERE hash = ?1)",
        [old_hash.as_slice()],
        |row| row.get::<_, i64>(0),
    )?;
    store.connection.execute(
        "INSERT INTO symbol_base (extraction_id, symbol_ordinal, position, name)
         VALUES (?1, 0, 0, 'LegacyBase')",
        [old_extraction],
    )?;
    store.connection.execute(
        "INSERT INTO symbol (extraction_id, ordinal, kind, name, start_byte, end_byte,
                             name_start, name_end)
         VALUES (?1, 1, 'class', 'OldType', 0, 14, 0, 3)",
        [old_extraction],
    )?;
    store.connection.execute(
        "INSERT INTO symbol (extraction_id, ordinal, parent_ordinal, kind, name,
                             start_byte, end_byte, name_start, name_end)
         VALUES (?1, 2, 1, 'method', 'nested', 3, 14, 3, 9)",
        [old_extraction],
    )?;
    let (old_owner, old_member) = store
        .read_calls(CURRENT_EXTRACTORS, QUERY_TIMEOUT, |snapshot| {
            let definitions =
                snapshot.file_definitions(&RelativePath::new("source.rs")?, Language::Rust, 10)?;
            Ok((
                definitions
                    .definitions
                    .iter()
                    .find(|definition| definition.symbol.name == "OldType")
                    .expect("old type")
                    .clone(),
                definitions
                    .definitions
                    .iter()
                    .find(|definition| definition.symbol.name == "nested")
                    .expect("old member")
                    .clone(),
            ))
        })?
        .expect("old generation");
    publish_named_generation(&mut store, "source.rs", current_hash, true)?;

    let query = SymbolQuery {
        name: "needle",
        ignore_case: false,
        kinds: &[],
    };
    let symbols = store
        .find_symbols(&query, 1, CURRENT_EXTRACTORS, QUERY_TIMEOUT)?
        .expect("current snapshot");
    assert_eq!(symbols.candidates.len(), 1);
    assert_eq!(symbols.candidates[0].path.as_str(), "source.rs");

    store
        .read_calls(CURRENT_EXTRACTORS, QUERY_TIMEOUT, |snapshot| {
            let definitions = snapshot.definitions(&query, Some(Language::Rust), 1)?;
            assert_eq!(definitions.definitions.len(), 1);
            assert_eq!(definitions.definitions[0].symbol.path.as_str(), "source.rs");
            let references = snapshot.references("needle", false, None, 1)?;
            assert_eq!(references.sites.len(), 1);
            assert_eq!(references.sites[0].path.as_str(), "source.rs");
            assert!(
                snapshot
                    .by_extraction(old_extraction, 1)?
                    .references
                    .is_empty()
            );
            assert!(snapshot.type_bases(old_extraction, 0)?.is_empty());
            assert!(snapshot.enclosing_types(old_extraction, 2, 4)?.is_empty());
            assert!(
                snapshot
                    .implementation_members(&old_owner, "nested", 10)?
                    .definitions
                    .is_empty()
            );
            assert!(snapshot.implementation_owner(&old_member)?.is_none());
            assert!(
                !snapshot.file_extraction_complete(&ContentHash::new(old_hash), Language::Rust)?
            );
            assert!(
                snapshot
                    .file_extraction_complete(&ContentHash::new(current_hash), Language::Rust)?
            );
            Ok(())
        })?
        .expect("current snapshot");
    Ok(())
}

fn publish_named_generation(
    store: &mut Store,
    path: &str,
    hash: [u8; 32],
    with_reference: bool,
) -> Result<GenerationId, StoreError> {
    let file = FileRecord {
        path: RelativePath::new(path)?,
        size: u64::try_from(FIXTURE_SOURCE_LEN)?,
        mtime_ns: 1,
        content_hash: Some(ContentHash::new(hash)),
        file_state: FileState::Hashed,
    };
    let mut extracted = definition(ByteRange::new(3, 9)?, None)?;
    extracted.symbols[0].name = "needle".to_owned();
    if with_reference {
        extracted.references.push(ExtractedReference {
            kind: ReferenceKind::Call,
            receiver: ReceiverKind::None,
            name: "needle".to_owned(),
            qualifier: None,
            receiver_type: None,
            receiver_path: None,
            receiver_class: None,
            plain_scope: None,
            import_ordinal: None,
            argument_count: None,
            enclosing: Some(0),
            range: ByteRange::new(9, 14)?,
            name_range: ByteRange::new(9, 12)?,
        });
    }
    let cached = CachedExtraction::new(
        ContentHash::new(hash),
        FIXTURE_EXTRACTOR.to_owned(),
        Language::Rust,
        FIXTURE_SOURCE_LEN,
        ExtractionOutcome::Ok(extracted),
    );
    store
        .publish_with_extractions(None, [file], &[cached], &HashSet::new(), CURRENT_EXTRACTORS)
        .map(|(generation, _)| generation)
}

#[test]
fn pinned_reader_returns_a_maintenance_warning_after_publication() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    let mut store = Store::open(&path)?;
    let first_generation = publish_definition(&mut store)?;
    let (_, files) = store.published_snapshot()?.expect("published generation");
    let cached = store.existing_extractions()?;

    let mut reader = Connection::open(&path)?;
    let pinned = reader.transaction()?;
    let pinned_generation: GenerationId =
        pinned.query_row("SELECT generation_id FROM published", [], |row| row.get(0))?;
    assert_eq!(pinned_generation, first_generation);
    let (generation, maintenance) =
        store.publish_with_extractions(None, files, &[], &cached, CURRENT_EXTRACTORS)?;

    assert!(
        maintenance
            .warnings
            .iter()
            .any(|warning| warning == "index WAL checkpoint is busy")
    );
    assert_ne!(generation, first_generation);
    let (published, _) = store.published_snapshot()?.expect("published generation");
    assert_eq!(published.id, generation);
    Ok(())
}
