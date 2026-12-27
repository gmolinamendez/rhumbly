use super::*;
use rhumbly_core::{ExtractedReference, ReceiverKind, ReferenceKind};

const OLD_EXTRACTOR: &str = "rhumbly.treesitter.rust/4";
const NEW_EXTRACTOR: &str = "rhumbly.treesitter.rust/5";

#[test]
fn v2_migration_preserves_rows_and_reports_missing_call_coverage() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    create_v1_index(&path)?;
    {
        let connection = Connection::open(&path)?;
        connection.execute_batch(include_str!(
            "../../../migrations/0002_structural_symbols.sql"
        ))?;
        connection.pragma_update(None, "user_version", 2)?;
        connection.execute(
            "INSERT INTO extraction (content_id, extractor, language, status, symbol_count)
             SELECT id, ?1, 'rust', 'ok', 1 FROM content",
            [OLD_EXTRACTOR],
        )?;
        connection.execute(
            "INSERT INTO symbol (extraction_id, ordinal, kind, name, start_byte, end_byte,
                                 name_start, name_end)
             SELECT id, 0, 'function', 'source', 0, 3, 0, 1 FROM extraction",
            [],
        )?;
    }

    let mut store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    let counts: (i64, i64) = store.connection.query_row(
        "SELECT symbol_count, reference_count FROM extraction WHERE extractor = ?1",
        [OLD_EXTRACTOR],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(counts, (1, 0));
    let rejected = store.connection.execute(
        "UPDATE extraction SET status = 'failed', symbol_count = 0, reference_count = 1",
        [],
    );
    assert!(matches!(
        rejected,
        Err(rusqlite::Error::SqliteFailure(error, _))
            if error.code == rusqlite::ErrorCode::ConstraintViolation
    ));
    store
        .read_calls(&[NEW_EXTRACTOR], QUERY_TIMEOUT, |snapshot| {
            assert_eq!(snapshot.generation.id, 4);
            assert_eq!(snapshot.coverage[&Language::Rust].missing(), 1);
            assert!(
                snapshot
                    .references("source", false, None, 10)?
                    .sites
                    .is_empty()
            );
            assert!(
                snapshot
                    .definitions(&symbol_query(), None, 10)?
                    .definitions
                    .is_empty()
            );
            Ok(())
        })?
        .expect("published generation");
    Ok(())
}

fn call(name: &str, enclosing: Option<u32>) -> Result<ExtractedReference, CoreError> {
    Ok(ExtractedReference {
        kind: ReferenceKind::Call,
        receiver: ReceiverKind::None,
        name: name.to_owned(),
        qualifier: None,
        receiver_type: None,
        receiver_path: None,
        receiver_class: None,
        plain_scope: None,
        import_ordinal: None,
        argument_count: None,
        enclosing,
        range: ByteRange::new(9, 14)?,
        name_range: ByteRange::new(9, 12)?,
    })
}

fn cached_calls(file: &FileRecord) -> Result<CachedExtraction, CoreError> {
    let mut extracted = definition(ByteRange::new(3, 9)?, None)?;
    extracted.skipped_references = 1;
    extracted.references = vec![call("Target", Some(0))?, call("invalid", Some(1))?];
    Ok(CachedExtraction::new(
        file.content_hash.expect("fixture digest"),
        NEW_EXTRACTOR.to_owned(),
        Language::Rust,
        FIXTURE_SOURCE_LEN,
        ExtractionOutcome::Ok(extracted),
    ))
}

#[test]
fn call_queries_scope_same_hash_paths_before_limit_and_keep_enclosing_identity()
-> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let files = [".rs", "a/.rs", "a.cs", "a.txt", "source.RS", "z.rs"].map(|path| record(path, 14));
    let cached = cached_calls(&files[0])?;
    assert_eq!(cached.skipped_references(), 2);
    assert_eq!(cached.state(), ExtractionState::Partial);
    store.publish_with_extractions(None, files, &[cached], &HashSet::new(), &[NEW_EXTRACTOR])?;

    store
        .read_calls(&[NEW_EXTRACTOR], QUERY_TIMEOUT, |snapshot| {
            assert!(
                snapshot
                    .references("target", false, None, 1)?
                    .sites
                    .is_empty()
            );
            assert!(
                snapshot
                    .references("target", true, Some(Language::CSharp), 1)?
                    .sites
                    .is_empty()
            );
            let calls = snapshot
                .references("target", true, Some(Language::Rust), 1)?
                .sites;
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].path.as_str(), "source.RS");
            let definition = calls[0].enclosing.as_ref().expect("enclosing definition");
            assert_eq!(definition.symbol.name, "source");
            assert_eq!(
                snapshot
                    .by_extraction(definition.extraction_id, 10)?
                    .references
                    .len(),
                1
            );
            let definitions = snapshot.definitions(&symbol_query(), None, 3)?.definitions;
            assert_eq!(definitions.len(), 2);
            assert_eq!(definitions[0].symbol.path, calls[0].path);
            assert_eq!(definitions[0].ordinal, definition.ordinal);
            assert_eq!(snapshot.coverage[&Language::Rust].partial, 2);
            Ok(())
        })?
        .expect("published generation");
    Ok(())
}
