use super::*;
use crate::{deadline::Watchdog, lookup::MAX_PATHS_PER_CONTENT, reference_write};
use rhumbly_core::{ExtractedReference, ReceiverKind, ReferenceKind};

const EXTRACTOR: &str = "rhumbly.treesitter.rust/5";

fn call_extraction(file: &FileRecord, names: &[&str]) -> CachedExtraction {
    let mut extracted = definition(ByteRange::new(3, 9).expect("range"), None).expect("fixture");
    extracted.references = names
        .iter()
        .map(|name| ExtractedReference {
            kind: ReferenceKind::Call,
            receiver: ReceiverKind::None,
            name: (*name).to_owned(),
            qualifier: None,
            receiver_type: None,
            receiver_path: None,
            receiver_class: None,
            plain_scope: None,
            import_ordinal: None,
            argument_count: None,
            enclosing: None,
            range: ByteRange::new(9, 14).expect("range"),
            name_range: ByteRange::new(9, 12).expect("range"),
        })
        .collect();
    CachedExtraction::new(
        file.content_hash.expect("fixture digest"),
        EXTRACTOR.to_owned(),
        Language::Rust,
        FIXTURE_SOURCE_LEN,
        ExtractionOutcome::Ok(extracted),
    )
}

fn publish_calls(store: &mut Store, paths: &[String], names: &[&str]) -> Result<(), StoreError> {
    let files: Vec<_> = paths.iter().map(|path| record(path, 14)).collect();
    let cached = call_extraction(&files[0], names);
    store.publish_with_extractions(None, files, &[cached], &HashSet::new(), &[EXTRACTOR])?;
    Ok(())
}

#[test]
fn watchdog_interrupts_a_runaway_statement_at_its_deadline() {
    let directory = tempdir().expect("create database directory");
    let store = Store::open(&directory.path().join("index.sqlite")).expect("open store");
    let watchdog = Watchdog::start(&store.connection, Duration::from_millis(20)).expect("start");

    let error: StoreError = store
        .connection
        .query_row(
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c)
             SELECT count(*) FROM c",
            [],
            |row| row.get::<_, i64>(0),
        )
        .expect_err("runaway statement is interrupted")
        .into();

    assert!(matches!(error, StoreError::Interrupted), "{error:?}");
    drop(watchdog);
    let still_usable: i64 = store
        .connection
        .query_row("SELECT 1", [], |row| row.get(0))
        .expect("connection works after the interrupt");
    assert_eq!(still_usable, 1);
}

#[test]
fn identical_content_expands_to_a_bounded_number_of_paths() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let paths: Vec<_> = (0..=MAX_PATHS_PER_CONTENT)
        .map(|index| format!("copy{index:04}.rs"))
        .collect();
    publish_calls(&mut store, &paths, &["Target"])?;

    store
        .read_calls(&[EXTRACTOR], QUERY_TIMEOUT, |snapshot| {
            let scan = snapshot.references("Target", false, None, 10_000)?;
            assert_eq!(scan.sites.len(), MAX_PATHS_PER_CONTENT);
            assert_eq!(scan.omitted_paths, 1);
            assert!(!scan.cap_hit);
            let limited = snapshot.references("Target", false, None, 3)?;
            assert_eq!(limited.sites.len(), 3);
            assert!(limited.cap_hit);
            assert_eq!(limited.sites[0].path.as_str(), "copy0000.rs");
            Ok(())
        })?
        .expect("published generation");
    Ok(())
}

#[test]
fn rows_rejected_by_the_case_filter_count_as_examined() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_calls(&mut store, &["a.rs".to_owned()], &["Target", "TARGET"])?;

    store
        .read_calls(&[EXTRACTOR], QUERY_TIMEOUT, |snapshot| {
            let exact = snapshot.references("target", false, None, 10)?;
            assert_eq!((exact.sites.len(), exact.examined), (0, 2));
            let folded = snapshot.references("target", true, None, 10)?;
            assert_eq!((folded.sites.len(), folded.examined), (2, 2));
            assert_eq!(snapshot.references("Target", true, None, 1)?.examined, 1);
            Ok(())
        })?
        .expect("published generation");
    Ok(())
}

#[test]
fn count_definitions_is_capped_and_scoped_to_one_language() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let paths: Vec<_> = ["a.rs", "b.rs", "c.rs"].map(str::to_owned).into();
    publish_calls(&mut store, &paths, &[])?;

    store
        .read_calls(&[EXTRACTOR], QUERY_TIMEOUT, |snapshot| {
            let query = symbol_query();
            assert_eq!(snapshot.count_definitions(&query, None, 10)?, 3);
            assert_eq!(snapshot.count_definitions(&query, None, 2)?, 2);
            assert_eq!(
                snapshot.count_definitions(&query, Some(Language::Php), 10)?,
                0
            );
            Ok(())
        })?
        .expect("published generation");
    Ok(())
}

#[test]
fn name_index_is_rebuilt_when_incoming_references_pass_the_threshold() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let file = record("a.rs", 14);
    store.publish_generation(None, [record("a.rs", 14)])?;

    for threshold in [1, 100] {
        store.connection.execute("DELETE FROM extraction", [])?;
        let cached = call_extraction(&file, &["Target", "Target"]);
        let transaction = store.connection.transaction()?;
        reference_write::publish_with_threshold(&transaction, &[cached], threshold)?;
        transaction.commit()?;
        let (indexes, rows): (i64, i64) = store.connection.query_row(
            "SELECT (SELECT count(*) FROM sqlite_schema WHERE name = 'reference_by_name'),
                    (SELECT count(*) FROM reference INDEXED BY reference_by_name
                     WHERE name = 'target' COLLATE NOCASE)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!((indexes, rows), (1, 2), "threshold {threshold}");
    }
    Ok(())
}

#[test]
fn publish_restores_the_connection_page_cache_setting() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let before: i64 = store
        .connection
        .pragma_query_value(None, "cache_size", |row| row.get(0))?;

    publish_calls(&mut store, &["a.rs".to_owned()], &["Target"])?;

    let after: i64 = store
        .connection
        .pragma_query_value(None, "cache_size", |row| row.get(0))?;
    assert_eq!(after, before);
    Ok(())
}

#[test]
fn corrupt_call_site_rows_are_skipped_and_counted() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_calls(&mut store, &["a.rs".to_owned()], &["Good", "Bad"])?;
    store
        .connection
        .execute("UPDATE reference SET kind = 'bogus' WHERE name = 'Bad'", [])?;
    store.connection.execute(
        "UPDATE reference SET receiver = 'bogus' WHERE name = 'Bad'",
        [],
    )?;

    store
        .read_calls(&[EXTRACTOR], QUERY_TIMEOUT, |snapshot| {
            let bad = snapshot.references("Bad", false, None, 10)?;
            assert_eq!((bad.sites.len(), bad.invalid), (0, 1));
            let good = snapshot.references("Good", false, None, 10)?;
            assert_eq!((good.sites.len(), good.invalid), (1, 0));
            let extraction = snapshot.by_extraction(good.sites[0].extraction_id, 10)?;
            assert_eq!((extraction.references.len(), extraction.invalid), (1, 1));
            Ok(())
        })?
        .expect("published generation");
    Ok(())
}

#[test]
fn symbol_candidates_expand_only_to_paths_of_the_extraction_language() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let paths = ["z.rs", "a.txt", "b.php", ".rs", "a.rs"].map(str::to_owned);
    publish_calls(&mut store, &paths, &[])?;

    let snapshot = store
        .find_symbols(&symbol_query(), 10, &[EXTRACTOR], QUERY_TIMEOUT)?
        .expect("published generation");

    let found: Vec<_> = snapshot
        .candidates
        .iter()
        .map(|candidate| candidate.path.as_str())
        .collect();
    assert_eq!(found, ["a.rs", "z.rs"]);
    assert!(!snapshot.timed_out);
    Ok(())
}

#[test]
fn invalidation_snapshot_enforces_fact_caps_and_deadline() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let file = record("a.rs", u64::try_from(FIXTURE_SOURCE_LEN)?);
    let mut extracted = definition(ByteRange::new(3, 9)?, None)?;
    extracted.symbols[0].bases = vec!["BaseA".to_owned(), "BaseB".to_owned()];
    extracted.references = ["CallA", "CallB", "CallC"]
        .into_iter()
        .map(|name| ExtractedReference {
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
            enclosing: None,
            range: ByteRange::new(9, 14).expect("range"),
            name_range: ByteRange::new(9, 12).expect("range"),
        })
        .collect();
    let cached = CachedExtraction::new(
        file.content_hash.expect("fixture digest"),
        EXTRACTOR.to_owned(),
        Language::Rust,
        FIXTURE_SOURCE_LEN,
        ExtractionOutcome::Ok(extracted),
    );
    let (generation, _) = store.publish_with_extractions(
        None,
        [file, record("b.rs", u64::try_from(FIXTURE_SOURCE_LEN)?)],
        &[cached],
        &HashSet::new(),
        &[EXTRACTOR],
    )?;

    // 2 extraction states, 2 symbols, 4 bases, 6 references total across a.rs + b.rs.
    let truncated =
        match store.invalidation_snapshot(generation, &[EXTRACTOR], 10, 5, QUERY_TIMEOUT)? {
            InvalidationSnapshotState::Available(snapshot) => Some(snapshot),
            _ => None,
        }
        .expect("expected available snapshot");
    assert!(!truncated.files_truncated);
    assert!(truncated.facts_truncated);
    assert!(truncated.extraction_states.is_empty());
    assert!(truncated.symbols.is_empty());
    assert!(truncated.references.is_empty());

    // Cap at 1 truncates on extraction_states immediately (2 > 1).
    let states_capped =
        store.invalidation_snapshot(generation, &[EXTRACTOR], 10, 1, QUERY_TIMEOUT)?;
    assert!(matches!(
        states_capped,
        InvalidationSnapshotState::Available(s) if s.facts_truncated
    ));

    // Cap at 3 passes states (2) and symbols (2), truncates on bases (4 > 3).
    let bases_capped =
        store.invalidation_snapshot(generation, &[EXTRACTOR], 10, 3, QUERY_TIMEOUT)?;
    assert!(matches!(
        bases_capped,
        InvalidationSnapshotState::Available(s) if s.facts_truncated
    ));

    // Cap at 6 succeeds for all tables.
    let full = match store.invalidation_snapshot(generation, &[EXTRACTOR], 10, 6, QUERY_TIMEOUT)? {
        InvalidationSnapshotState::Available(snapshot) => Some(snapshot),
        _ => None,
    }
    .expect("expected available full snapshot");
    assert!(!full.facts_truncated);
    assert_eq!(full.extraction_states.len(), 2);
    assert_eq!(full.symbols.len(), 2);
    assert_eq!(full.references.len(), 6);

    let timed_out = store.invalidation_snapshot(generation, &[EXTRACTOR], 10, 6, Duration::ZERO);
    assert!(matches!(timed_out, Err(StoreError::Interrupted)));
    Ok(())
}
