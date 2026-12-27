use super::*;

mod migration;
use rhumbly_core::{ExtractedReference, ReceiverKind, ReferenceKind};
use rusqlite::params;

#[test]
fn invalid_receiver_paths_are_cleared_without_losing_the_site_or_direct_type()
-> Result<(), StoreError> {
    let valid = [
        "Type",
        "@type:Factory",
        "@type:Factory.make().Item.next().End",
        "@scoped:Factory.make().Item",
        &"é".repeat(128),
    ];
    let invalid = [
        "",
        "@type:",
        "@wrong:T",
        "@type:@T",
        "@scoped:",
        "@scoped:Factory.@scoped:Item",
        "T..b",
        "T.a.",
        "T.a.b.c.d.e",
        "T.a()()",
        "T.a(1)",
        "T.()",
        "T.a:b",
        "T. a",
        "T.a\u{85}",
        "T.x\0",
        &"é".repeat(129),
    ];
    let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
    extraction.references = valid
        .into_iter()
        .chain(invalid)
        .map(|path| reference(ReceiverKind::Expression, path))
        .collect::<Result<_, _>>()?;
    extraction
        .references
        .push(reference(ReceiverKind::SelfLike, "Type.Item")?);
    let result = cache(extraction);
    assert_eq!(result.state(), ExtractionState::Ok);
    assert_eq!(result.skipped_references(), 0);
    assert_eq!(result.references().len(), valid.len() + invalid.len() + 1);
    for (index, row) in result.references().iter().enumerate() {
        assert_eq!(row.receiver_path.as_deref(), valid.get(index).copied());
        assert_eq!(
            row.receiver_type.as_deref(),
            (row.receiver == ReceiverKind::Expression).then_some("Direct")
        );
    }
    Ok(())
}

fn reference(receiver: ReceiverKind, path: &str) -> Result<ExtractedReference, StoreError> {
    Ok(ExtractedReference {
        kind: ReferenceKind::Call,
        name: "target".to_owned(),
        qualifier: None,
        receiver,
        receiver_type: Some("Direct".to_owned()),
        receiver_path: Some(path.to_owned()),
        receiver_class: None,
        plain_scope: None,
        import_ordinal: None,
        argument_count: None,
        name_range: ByteRange::new(5, 11)?,
        range: ByteRange::new(3, 13)?,
        enclosing: Some(0),
    })
}

fn cache(extraction: Extraction) -> CachedExtraction {
    CachedExtraction::new(
        record("source.rs", FIXTURE_SOURCE_LEN as u64)
            .content_hash
            .expect("fixture digest"),
        FIXTURE_EXTRACTOR.to_owned(),
        Language::Rust,
        FIXTURE_SOURCE_LEN,
        ExtractionOutcome::Ok(extraction),
    )
}

#[test]
fn invalid_value_types_are_cleared_without_losing_symbols() -> Result<(), StoreError> {
    let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
    let symbol = || {
        definition(ByteRange::new(3, 9).expect("range"), None)
            .expect("fixture")
            .symbols
            .pop()
            .expect("fixture symbol")
    };
    let valid = [
        SymbolKind::Field,
        SymbolKind::Property,
        SymbolKind::Method,
        SymbolKind::Function,
        SymbolKind::Constant,
        SymbolKind::Static,
    ];
    let invalid = [
        "",
        "A.B",
        "A\\B",
        "A::B",
        "A<B>",
        "A?",
        "&A",
        "(A)",
        "A,B",
        "A|B",
        "A[]",
        "A\u{a0}B",
        "A\0",
        "A+B",
        "@A",
        "2A",
        "void",
        "var",
        "dynamic",
        "mixed",
        "object",
        "Self",
        "static",
        "Task",
        "ValueTask",
        "IEnumerable",
        &"A".repeat(1025),
    ];
    extraction.symbols = valid
        .iter()
        .map(|&kind| ExtractedSymbol {
            kind,
            value_type: Some("Válue_2".to_owned()),
            ..symbol()
        })
        .chain(invalid.iter().map(|name| ExtractedSymbol {
            value_type: Some((*name).to_owned()),
            ..symbol()
        }))
        .chain([ExtractedSymbol {
            kind: SymbolKind::Class,
            value_type: Some("WrongKind".to_owned()),
            ..symbol()
        }])
        .collect();
    let result = cache(extraction);
    assert_eq!(result.state(), ExtractionState::Ok);
    assert_eq!(result.skipped_symbols(), 0);
    assert_eq!(result.symbols().len(), valid.len() + invalid.len() + 1);
    for (index, symbol) in result.symbols().iter().enumerate() {
        assert_eq!(
            symbol.value_type.as_deref(),
            (index < valid.len()).then_some("Válue_2")
        );
    }
    Ok(())
}

#[test]
fn schema_checks_reject_wrong_kinds_and_out_of_range_metadata() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
    extraction
        .references
        .push(reference(ReceiverKind::Expression, "Type.Item")?);
    store.publish_with_extractions(
        None,
        [record("source.rs", 14)],
        &[cache(extraction)],
        &HashSet::new(),
        CURRENT_EXTRACTORS,
    )?;

    for invalid in [String::new(), "A".repeat(1025)] {
        assert_check(
            store
                .connection
                .execute("UPDATE reference SET receiver_path = ?1", [&invalid]),
        );
        assert_check(
            store
                .connection
                .execute("UPDATE symbol SET value_type = ?1", [&invalid]),
        );
    }
    assert_check(store.connection.execute(
        "UPDATE reference SET receiver = 'self_like', receiver_type = NULL",
        [],
    ));
    assert_check(
        store
            .connection
            .execute("UPDATE symbol SET kind = 'class', value_type = 'Type'", []),
    );
    assert_corrupt_metadata_is_optional(&mut store)
}

fn assert_corrupt_metadata_is_optional(store: &mut Store) -> Result<(), StoreError> {
    // Legacy/tampered metadata can pass SQLite's length check yet fail UTF-8 decoding.
    let bad_text: &[u8] = &[0xff];
    store.connection.execute(
        "UPDATE reference SET receiver_path = CAST(?1 AS TEXT)",
        params![bad_text],
    )?;
    store.connection.execute(
        "UPDATE symbol SET value_type = CAST(?1 AS TEXT)",
        params![bad_text],
    )?;
    store
        .read_calls(CURRENT_EXTRACTORS, QUERY_TIMEOUT, |snapshot| {
            let sites = snapshot.references("target", false, None, 10)?;
            let definitions = snapshot.definitions(&symbol_query(), None, 10)?;
            assert_eq!(sites.invalid + definitions.invalid, 0);
            assert_eq!(definitions.definitions[0].value_type, None);
            let enclosing = sites.sites[0]
                .enclosing
                .as_ref()
                .expect("enclosing definition");
            assert_eq!(enclosing.value_type, None);
            let reference = &sites.sites[0].reference;
            assert_eq!(reference.receiver_type.as_deref(), Some("Direct"));
            assert!(
                reference
                    .receiver_path
                    .as_deref()
                    .is_some_and(|path| rhumbly_core::ReceiverPath::parse(path).is_none())
            );
            Ok(())
        })?
        .expect("published snapshot");
    Ok(())
}

fn assert_check(result: rusqlite::Result<usize>) {
    assert!(
        matches!(result, Err(rusqlite::Error::SqliteFailure(code, _))
        if code.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_CHECK),
        "{result:?}"
    );
}
