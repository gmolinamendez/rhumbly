use super::*;
use rhumbly_core::{
    ByteRange, ExtractedSymbol, Extraction, ExtractionStatus, Language, SymbolKind,
};
use std::path::Path;

mod arity;
mod bounds;
mod calls;
mod generations;
mod import_names;
mod imports;
mod lookup;
mod partial_types;
mod plain_scope;
mod receiver_class;
mod receiver_type;
mod type_arity;
mod type_hierarchy;
mod value_types;

const FIXTURE_EXTRACTOR: &str = r#"fixture"rust"#;
const FIXTURE_SOURCE_LEN: usize = 14;
const CURRENT_EXTRACTORS: &[&str] = &[FIXTURE_EXTRACTOR];
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);

fn create_v1_index(path: &Path) -> Result<(), StoreError> {
    let connection = Connection::open(path)?;
    connection.execute_batch(include_str!("../../migrations/0001_init.sql"))?;
    connection.pragma_update(None, "application_id", APPLICATION_ID)?;
    connection.pragma_update(None, "user_version", 1)?;
    connection.execute_batch(
        "INSERT INTO generation VALUES (4, '1234567890abcdef1234567890abcdef12345678', 99, 1);
         INSERT INTO file VALUES (4, 'source.rs', 3, 10, X'0707070707070707070707070707070707070707070707070707070707070707', 'hashed');
         INSERT INTO published VALUES (1, 4);
         INSERT INTO meta VALUES ('canonical_root', '/fixture');",
    )?;
    Ok(())
}

#[test]
fn migration_upgrades_v1_and_preserves_the_published_snapshot() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    create_v1_index(&path)?;

    let mut store = Store::open(&path)?;

    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    let (generation, files) = store.published_snapshot()?.expect("prior publication");
    assert_eq!(generation.id, 4);
    assert_eq!(
        generation.revision,
        Some(Revision::new("1234567890abcdef1234567890abcdef12345678")?)
    );
    assert_eq!(files, [record("source.rs", 3)]);
    assert_eq!(store.canonical_root()?.as_deref(), Some("/fixture"));
    let content: (Vec<u8>, i64) =
        store
            .connection
            .query_row("SELECT hash, size FROM content", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
    assert_eq!(content, (vec![7; 32], 3));
    let snapshot = store
        .find_symbols(&symbol_query(), 10, CURRENT_EXTRACTORS, QUERY_TIMEOUT)?
        .expect("prior publication");
    let rust = &snapshot.coverage[&Language::Rust];
    assert_eq!((rust.files, rust.extracted, rust.failed), (1, 0, 0));
    Ok(())
}

#[test]
fn read_only_open_requires_reindex_for_v1_without_changing_it() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    create_v1_index(&path)?;
    let before = std::fs::read(&path).expect("read v1 database");

    assert!(matches!(
        Store::open_existing(&path),
        Err(StoreError::NeedsReindex(1))
    ));

    assert_eq!(std::fs::read(&path).expect("read v1 database"), before);
    Ok(())
}

fn definition(name_range: ByteRange, parent: Option<u32>) -> Result<Extraction, CoreError> {
    Ok(Extraction {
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
            kind: SymbolKind::Function,
            name: "source".to_owned(),
            container: None,
            range: ByteRange::new(0, 14)?,
            name_range,
            parent,
        }],
    })
}

fn publish_definition(store: &mut Store) -> Result<GenerationId, StoreError> {
    let file = record("source.rs", u64::try_from(FIXTURE_SOURCE_LEN)?);
    let extracted = CachedExtraction::new(
        file.content_hash.expect("fixture digest"),
        FIXTURE_EXTRACTOR.to_owned(),
        Language::Rust,
        FIXTURE_SOURCE_LEN,
        ExtractionOutcome::Ok(definition(ByteRange::new(3, 9)?, None)?),
    );
    assert_eq!(extracted.symbols().len(), 1);
    store
        .publish_with_extractions(
            None,
            [file],
            &[extracted],
            &HashSet::new(),
            CURRENT_EXTRACTORS,
        )
        .map(|(generation, _)| generation)
}

#[test]
fn sqlite_rejects_a_name_range_outside_its_definition() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_definition(&mut store)?;

    let error = store
        .connection
        .execute("UPDATE symbol SET name_end = end_byte + 1", [])
        .expect_err("reject out-of-bounds name");
    assert!(matches!(
        error,
        rusqlite::Error::SqliteFailure(error, _)
            if error.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_CHECK
    ));
    Ok(())
}

#[test]
fn publishing_without_a_file_retains_the_previous_generation_facts() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_definition(&mut store)?;

    store.publish_generation(None, [])?;

    let counts: (i64, i64, i64) = store.connection.query_row(
        "SELECT (SELECT count(*) FROM content), (SELECT count(*) FROM extraction),
                (SELECT count(*) FROM symbol)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(counts, (1, 1, 1));
    Ok(())
}

#[test]
fn a_missing_reused_extraction_preserves_the_published_generation() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let generation = publish_definition(&mut store)?;
    let cached = store.existing_extractions()?;
    assert_eq!(cached.len(), 1);
    store.connection.execute("DELETE FROM extraction", [])?;

    let result = store.publish_with_extractions(
        None,
        [record("other.rs", 3)],
        &[],
        &cached,
        CURRENT_EXTRACTORS,
    );

    assert!(matches!(result, Err(StoreError::ExtractionCacheChanged)));
    let (published, _) = store.published_snapshot()?.expect("prior publication");
    assert_eq!(published.id, generation);
    Ok(())
}

#[test]
fn invalid_adapter_ranges_and_parents_produce_failed_cache_entries() -> Result<(), StoreError> {
    let hash = ContentHash::new([7; 32]);
    for (name_range, parent) in [
        (ByteRange::new(15, 16)?, None),
        (ByteRange::new(3, 9)?, Some(0)),
    ] {
        let cached = CachedExtraction::new(
            hash,
            FIXTURE_EXTRACTOR.to_owned(),
            Language::Rust,
            FIXTURE_SOURCE_LEN,
            ExtractionOutcome::Ok(definition(name_range, parent)?),
        );

        assert_eq!(cached.state(), ExtractionState::Failed);
        assert!(cached.symbols().is_empty());
    }
    Ok(())
}

#[test]
fn publication_retires_old_extractor_rows_even_when_content_is_still_present()
-> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_definition(&mut store)?;
    let (_, files) = store.published_snapshot()?.expect("published files");
    store.connection.execute(
        "INSERT INTO extraction (content_id, extractor, language, status)
         SELECT id, 'retired-fixture', 'rust', 'ok' FROM content",
        [],
    )?;
    assert_eq!(store.existing_extractions()?.len(), 2);

    store.publish_with_extractions(None, files, &[], &HashSet::new(), CURRENT_EXTRACTORS)?;

    let extractors = store.existing_extractions()?;
    assert_eq!(extractors.len(), 1);
    assert!(
        extractors
            .iter()
            .all(|(_, extractor)| extractor != "retired-fixture")
    );
    Ok(())
}

#[test]
fn lookup_uses_the_supplied_extractor_ids_for_candidates_and_coverage() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_definition(&mut store)?;
    let query = symbol_query();

    let matching = store
        .find_symbols(&query, 10, CURRENT_EXTRACTORS, QUERY_TIMEOUT)?
        .expect("published generation");
    assert_eq!(matching.candidates.len(), 1);
    assert_eq!(matching.candidates[0].extractor, FIXTURE_EXTRACTOR);
    assert_eq!(matching.coverage[&Language::Rust].extracted, 1);

    let excluded = store
        .find_symbols(&query, 10, &[], QUERY_TIMEOUT)?
        .expect("published generation");
    assert!(excluded.candidates.is_empty());
    assert_eq!(excluded.coverage[&Language::Rust].extracted, 0);
    Ok(())
}

fn symbol_query() -> SymbolQuery<'static> {
    SymbolQuery {
        name: "source",
        ignore_case: false,
        kinds: &[],
    }
}
