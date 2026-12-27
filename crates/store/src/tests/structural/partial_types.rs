use super::*;
use rhumbly_core::{ExtractedSymbol, Extraction, ExtractionStatus};

#[test]
fn partial_type_members_require_a_sibling_type_declaration() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let part = file("part.rs", 1, symbols(true));
    let impl_only = file("impl_only.rs", 2, symbols(false));
    let other = file("other.rs", 3, other_type());
    let changed = file(
        "host.rs",
        4,
        vec![symbol(SymbolKind::Struct, "Host", None, 0)],
    );
    store.publish_with_extractions(
        None,
        [part.0, impl_only.0, other.0, changed.0],
        &[part.1, impl_only.1, other.1, changed.1],
        &HashSet::new(),
        CURRENT_EXTRACTORS,
    )?;

    let scan = store
        .read_calls(CURRENT_EXTRACTORS, QUERY_TIMEOUT, |snapshot| {
            snapshot.partial_type_members(
                Language::Rust,
                PartialTypeQuery {
                    qualified_name: "Host",
                    name: "Host",
                    container: None,
                    kind: SymbolKind::Struct,
                },
                &["host.rs"],
                10,
            )
        })?
        .expect("published generation");

    assert!(!scan.cap_hit);
    assert_eq!(scan.invalid, 0);
    assert_eq!(scan.definitions.len(), 1);
    let member = &scan.definitions[0];
    assert_eq!(member.symbol.path.as_str(), "part.rs");
    assert_eq!(member.symbol.name, "save");
    assert_eq!(member.symbol.kind, SymbolKind::Method);
    assert_eq!(member.symbol.container.as_deref(), Some("Host"));

    let empty = store
        .read_calls(CURRENT_EXTRACTORS, QUERY_TIMEOUT, |snapshot| {
            snapshot.partial_type_members(
                Language::Rust,
                PartialTypeQuery {
                    qualified_name: "Host",
                    name: "Host",
                    container: None,
                    kind: SymbolKind::Struct,
                },
                &["host.rs"],
                0,
            )
        })?
        .expect("published generation");
    assert!(!empty.cap_hit);
    assert!(empty.definitions.is_empty());
    Ok(())
}

fn file(path: &str, byte: u8, symbols: Vec<ExtractedSymbol>) -> (FileRecord, CachedExtraction) {
    let mut record = record(path, 20);
    let hash = ContentHash::new([byte; 32]);
    record.content_hash = Some(hash);
    let extraction = Extraction {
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
        symbols,
    };
    let cached = CachedExtraction::new(
        hash,
        FIXTURE_EXTRACTOR.to_owned(),
        Language::Rust,
        20,
        ExtractionOutcome::Ok(extraction),
    );
    (record, cached)
}

fn symbols(declare_type: bool) -> Vec<ExtractedSymbol> {
    let mut symbols = Vec::new();
    if declare_type {
        symbols.push(symbol(SymbolKind::Struct, "Host", None, 0));
    }
    symbols.push(symbol(
        SymbolKind::Method,
        "save",
        Some("Host"),
        u32::try_from(symbols.len()).expect("ordinal"),
    ));
    symbols
}

fn other_type() -> Vec<ExtractedSymbol> {
    vec![
        symbol(SymbolKind::Struct, "Widget", None, 0),
        symbol(SymbolKind::Method, "save", Some("Widget"), 1),
    ]
}

fn symbol(kind: SymbolKind, name: &str, container: Option<&str>, parent: u32) -> ExtractedSymbol {
    let start = u64::from(parent) * 8;
    ExtractedSymbol {
        bases: Vec::new(),
        extension_receiver: None,
        value_type: None,
        param_min: None,
        param_max: None,
        type_arity: None,
        kind,
        name: name.to_owned(),
        container: container.map(str::to_owned),
        range: ByteRange::new(start, start + 8).expect("range"),
        name_range: ByteRange::new(start, start + 4).expect("name range"),
        parent: if parent > 0 { Some(parent - 1) } else { None },
    }
}
