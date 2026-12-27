use super::*;
use rhumbly_core::{ExtractedReference, ReceiverKind, ReferenceKind};

mod global_marker;
mod migration;

fn symbol(kind: SymbolKind) -> ExtractedSymbol {
    ExtractedSymbol {
        kind,
        ..definition(ByteRange::new(3, 9).expect("range"), None)
            .expect("fixture")
            .symbols
            .remove(0)
    }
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

fn call(receiver_type: Option<&str>, receiver_path: Option<&str>) -> ExtractedReference {
    ExtractedReference {
        kind: ReferenceKind::Call,
        name: "target".to_owned(),
        qualifier: None,
        receiver: ReceiverKind::Expression,
        receiver_type: receiver_type.map(str::to_owned),
        receiver_path: receiver_path.map(str::to_owned),
        receiver_class: None,
        plain_scope: None,
        import_ordinal: None,
        argument_count: None,
        name_range: ByteRange::new(5, 11).expect("range"),
        range: ByteRange::new(3, 13).expect("range"),
        enclosing: Some(0),
    }
}

#[test]
fn type_arity_is_kept_only_for_csharp_type_declarations() -> Result<(), StoreError> {
    use SymbolKind::{Class, Delegate, Enum, Interface, Method, Record, Struct, Trait};

    let cases = [
        (Language::CSharp, Class, Some(0), Some(0)),
        (Language::CSharp, Struct, Some(3), Some(3)),
        (Language::CSharp, Interface, Some(63), Some(63)),
        (Language::CSharp, Record, Some(1), Some(1)),
        (Language::CSharp, Delegate, Some(2), Some(2)),
        (Language::CSharp, Enum, Some(0), Some(0)),
        (Language::CSharp, Class, None, None),
        (Language::CSharp, Class, Some(64), None),
        (Language::CSharp, Class, Some(u32::MAX), None),
        (Language::CSharp, Method, Some(1), None),
        (Language::Php, Class, Some(1), None),
        (Language::Rust, Struct, Some(1), None),
        (Language::Rust, Trait, Some(0), None),
    ];
    for (language, kind, written, expected) in cases {
        let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
        extraction.symbols = vec![ExtractedSymbol {
            type_arity: written,
            ..symbol(kind)
        }];
        let result = cached(language, extraction);
        // The symbol survives and the extraction stays complete.
        assert_eq!(result.state(), ExtractionState::Ok);
        assert_eq!(result.symbols().len(), 1);
        assert_eq!(
            result.symbols()[0].type_arity,
            expected,
            "{language:?} {kind:?} {written:?}"
        );
    }
    Ok(())
}

type Hints = (Option<String>, Vec<String>, Option<String>, Option<String>);

/// Writes one hint through every column that accepts it and returns what survives, in the order
/// extension receiver, bases, value type, receiver type.
fn sanitized(language: Language, hint: &str) -> Result<Hints, StoreError> {
    let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
    extraction.symbols = vec![
        ExtractedSymbol {
            extension_receiver: Some(hint.to_owned()),
            ..symbol(SymbolKind::Method)
        },
        ExtractedSymbol {
            bases: vec![hint.to_owned()],
            ..symbol(SymbolKind::Class)
        },
        ExtractedSymbol {
            value_type: Some(hint.to_owned()),
            ..symbol(SymbolKind::Property)
        },
    ];
    extraction.references = vec![call(Some(hint), None)];
    let result = cached(language, extraction);
    // A malformed hint never drops a symbol or a reference.
    assert_eq!(result.symbols().len(), 3, "{hint}");
    assert_eq!(result.references().len(), 1, "{hint}");
    let symbols = result.symbols();
    Ok((
        symbols[0].extension_receiver.clone(),
        symbols[1].bases.clone(),
        symbols[2].value_type.clone(),
        result.references()[0].receiver_type.clone(),
    ))
}

#[test]
fn csharp_hint_suffixes_are_validated_and_malformed_ones_are_stripped() -> Result<(), StoreError> {
    for (written, kept) in [
        ("Foo`0", "Foo`0"),
        ("Foo`2", "Foo`2"),
        ("Foo`63", "Foo`63"),
        ("Foo", "Foo"),
        ("Foo`64", "Foo"),
        ("Foo`01", "Foo"),
        ("Foo`", "Foo"),
        ("Foo`-1", "Foo"),
        ("Foo`1`2", "Foo"),
    ] {
        let (extension, bases, value, receiver) = sanitized(Language::CSharp, written)?;
        assert_eq!(extension.as_deref(), Some(kept), "{written}");
        assert_eq!(bases, [kept], "{written}");
        assert_eq!(value.as_deref(), Some(kept), "{written}");
        assert_eq!(receiver.as_deref(), Some(kept), "{written}");
    }
    // A bare backtick leaves no name, so the hint is dropped like any malformed name.
    let (extension, bases, value, receiver) = sanitized(Language::CSharp, "`")?;
    assert_eq!(
        (extension, bases, value, receiver),
        (None, vec![], None, None)
    );
    Ok(())
}

#[test]
fn sentinels_stay_sentinels_with_a_suffix_and_other_languages_record_none() -> Result<(), StoreError>
{
    for sentinel in ["Task`0", "Task`1", "void`0", "IEnumerable`1"] {
        let (_, _, value, _) = sanitized(Language::CSharp, sentinel)?;
        assert_eq!(value, None, "{sentinel}");
    }
    for language in [Language::Php, Language::Rust] {
        let (extension, bases, value, receiver) = sanitized(language, "Foo`2")?;
        assert_eq!(extension.as_deref(), Some("Foo"));
        assert_eq!(bases, ["Foo"]);
        assert_eq!(value.as_deref(), Some("Foo"));
        assert_eq!(receiver.as_deref(), Some("Foo"));
    }
    Ok(())
}

#[test]
fn base_deduplication_keeps_the_arity_suffix() -> Result<(), StoreError> {
    let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
    extraction.symbols = vec![ExtractedSymbol {
        bases: ["Base`1", "Base`2", "Base`1", "Base"]
            .map(str::to_owned)
            .to_vec(),
        ..symbol(SymbolKind::Class)
    }];
    let result = cached(Language::CSharp, extraction);
    assert_eq!(result.symbols()[0].bases, ["Base`1", "Base`2", "Base"]);
    Ok(())
}

#[test]
fn receiver_path_heads_keep_valid_suffixes_strip_malformed_ones_and_reject_member_suffixes()
-> Result<(), StoreError> {
    let cases = [
        ("Foo`1", Some("Foo`1")),
        ("@type:Foo`0", Some("@type:Foo`0")),
        ("@scoped:Foo`63.Item", Some("@scoped:Foo`63.Item")),
        ("Foo`2.make().Item", Some("Foo`2.make().Item")),
        // A malformed head suffix is stripped; the path is kept with an unknown arity.
        ("Foo`64", Some("Foo")),
        ("Foo`01.Item", Some("Foo.Item")),
        ("@type:Foo`", Some("@type:Foo")),
        ("Foo`1`1", Some("Foo")),
        // A suffix on a member, or no head name, loses the path.
        ("Foo.Item`1", None),
        ("Foo.make`1()", None),
        ("`1.Item", None),
    ];
    let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
    extraction.references = cases
        .iter()
        .map(|(path, _)| call(Some("Direct"), Some(path)))
        .collect();
    let result = cached(Language::CSharp, extraction);
    assert_eq!(result.references().len(), cases.len());
    for (row, (path, expected)) in result.references().iter().zip(cases) {
        assert_eq!(row.receiver_path.as_deref(), expected, "{path}");
        assert_eq!(row.receiver_type.as_deref(), Some("Direct"));
    }
    Ok(())
}

#[test]
fn php_and_rust_path_heads_lose_their_suffix() -> Result<(), StoreError> {
    for language in [Language::Php, Language::Rust] {
        let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
        extraction.references = vec![call(None, Some("@type:Foo`1.Item"))];
        let result = cached(language, extraction);
        assert_eq!(
            result.references()[0].receiver_path.as_deref(),
            Some("@type:Foo.Item")
        );
    }
    Ok(())
}

#[test]
fn one_invalid_base_name_drops_every_base_of_the_type() -> Result<(), StoreError> {
    let mut extraction = definition(ByteRange::new(3, 9)?, None)?;
    extraction.symbols = vec![ExtractedSymbol {
        bases: vec!["Good".to_owned(), "`".to_owned()],
        ..symbol(SymbolKind::Class)
    }];
    let result = cached(Language::CSharp, extraction);
    assert_eq!(result.symbols().len(), 1);
    assert!(result.symbols()[0].bases.is_empty());
    assert_eq!(result.skipped_symbols(), 2);
    assert_eq!(result.state(), ExtractionState::Partial);
    Ok(())
}

#[test]
fn schema_rejects_invalid_raw_type_arity_inserts() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let _ = receiver_type::seed_index(&path, &migration::FIXTURES, 7)?;
    let store = Store::open(&path)?;
    let insert = |kind: &str, arity: i64| {
        store.connection.execute(
            "INSERT INTO symbol (extraction_id, ordinal, kind, name, start_byte, end_byte,
                                 name_start, name_end, type_arity)
             SELECT id, 1, ?1, 'Type', 0, 8, 0, 4, ?2 FROM extraction",
            params![kind, arity],
        )
    };
    for (kind, arity) in [
        ("class", 64),
        ("class", -1),
        ("method", 0),
        ("function", 1),
        ("trait", 0),
    ] {
        assert_check(insert(kind, arity));
    }
    for (kind, arity) in [("enum", 0), ("delegate", 63)] {
        store
            .connection
            .execute("DELETE FROM symbol WHERE ordinal = 1", [])?;
        assert!(insert(kind, arity).is_ok(), "{kind} {arity}");
    }
    Ok(())
}

fn assert_check(result: rusqlite::Result<usize>) {
    assert!(
        matches!(result, Err(rusqlite::Error::SqliteFailure(code, _))
        if code.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_CHECK),
        "{result:?}"
    );
}
