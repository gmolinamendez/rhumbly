use super::*;
use rhumbly_core::{ExtractedReference, ReceiverKind, ReferenceKind};

mod migration;

#[test]
fn invalid_symbol_arity_is_sanitized_without_dropping_symbols() -> Result<(), StoreError> {
    use SymbolKind::{Class, Constructor, Function, Method};

    let mut extraction = definition(ByteRange::new(0, 6)?, None)?;
    extraction.symbols.clear();
    let cases = [
        (Class, None, (Some(1), Some(2)), (None, None)),
        (Method, None, (None, Some(2)), (None, None)),
        (Method, None, (Some(256), None), (None, None)),
        (Method, None, (Some(3), Some(2)), (None, None)),
        (Method, None, (Some(1), Some(256)), (Some(1), None)),
        (Method, Some(""), (Some(1), Some(2)), (None, None)),
        (Function, Some("Type"), (Some(1), Some(2)), (None, None)),
        (Method, Some("Type"), (Some(1), Some(2)), (Some(1), Some(2))),
        (Constructor, None, (Some(0), Some(0)), (Some(0), Some(0))),
        (
            Function,
            None,
            (Some(255), Some(255)),
            (Some(255), Some(255)),
        ),
    ];
    extraction.symbols = cases
        .iter()
        .map(
            |&(kind, receiver, (param_min, param_max), _)| ExtractedSymbol {
                kind,
                extension_receiver: receiver.map(str::to_owned),
                param_min,
                param_max,
                ..definition(ByteRange::new(0, 6).expect("fixture range"), None)
                    .expect("fixture extraction")
                    .symbols
                    .remove(0)
            },
        )
        .collect();
    let cache = cached(Language::CSharp, extraction);
    assert_eq!(cache.state(), ExtractionState::Ok);
    assert_eq!(cache.symbols().len(), cases.len());
    for (symbol, (_, _, _, counts)) in cache.symbols().iter().zip(cases) {
        assert_eq!((symbol.param_min, symbol.param_max), counts);
    }
    assert!(cache.symbols()[5].extension_receiver.is_none());
    assert!(cache.symbols()[7].extension_receiver.is_some());
    Ok(())
}

#[test]
fn argument_counts_above_255_are_cleared_and_rust_has_no_arity() -> Result<(), StoreError> {
    for language in [Language::CSharp, Language::Php, Language::Rust] {
        let mut extraction = definition(ByteRange::new(0, 6)?, None)?;
        extraction.symbols[0].param_min = Some(1);
        extraction.symbols[0].param_max = Some(1);
        for count in [Some(0), Some(255), Some(256), None] {
            extraction.references.push(ExtractedReference {
                kind: ReferenceKind::Call,
                name: "target".to_owned(),
                qualifier: None,
                receiver: ReceiverKind::None,
                receiver_type: None,
                receiver_path: None,
                receiver_class: None,
                plain_scope: None,
                import_ordinal: None,
                argument_count: count,
                name_range: ByteRange::new(5, 11)?,
                range: ByteRange::new(5, 13)?,
                enclosing: Some(0),
            });
        }
        let cache = cached(language, extraction);
        assert_eq!(cache.state(), ExtractionState::Ok);
        let supported = language != Language::Rust;
        assert_eq!(cache.symbols()[0].param_min, supported.then_some(1));
        assert_eq!(cache.symbols()[0].param_max, supported.then_some(1));
        let counts: Vec<_> = cache
            .references()
            .iter()
            .map(|row| row.argument_count)
            .collect();
        assert_eq!(
            counts,
            [supported.then_some(0), supported.then_some(255), None, None]
        );
    }
    Ok(())
}

fn cached(language: Language, extraction: Extraction) -> CachedExtraction {
    CachedExtraction::new(
        ContentHash::new([0; 32]),
        FIXTURE_EXTRACTOR.to_owned(),
        language,
        FIXTURE_SOURCE_LEN,
        ExtractionOutcome::Ok(extraction),
    )
}

#[test]
fn schema_rejects_invalid_raw_arity_inserts() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let _ = receiver_type::seed_index(&path, &migration::FIXTURES, 6)?;
    let store = Store::open(&path)?;
    for (kind, min, max) in [
        ("class", Some(0), None),
        ("method", Some(-1), None),
        ("function", Some(256), None),
        ("constructor", None, Some(0)),
        ("method", Some(2), Some(1)),
        ("method", Some(2), Some(256)),
    ] {
        check(store.connection.execute(
            "INSERT INTO symbol (extraction_id, ordinal, kind, name, start_byte, end_byte,
                                 name_start, name_end, param_min, param_max)
             SELECT id, 1, ?1, 'target', 0, 8, 0, 6, ?2, ?3 FROM extraction",
            params![kind, min, max],
        ));
    }
    for count in [-1, 256] {
        check(store.connection.execute(
            "INSERT INTO reference (extraction_id, ordinal, kind, receiver, name,
                                    start_byte, end_byte, name_start, name_end, argument_count)
             SELECT id, 1, 'call', 'none', 'target', 0, 8, 0, 6, ?1 FROM extraction",
            [count],
        ));
    }
    Ok(())
}

fn check(result: rusqlite::Result<usize>) {
    assert!(
        matches!(result, Err(rusqlite::Error::SqliteFailure(code, _))
        if code.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_CHECK),
        "{result:?}"
    );
}
