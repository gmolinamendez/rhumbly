use super::{receiver_type::seed_index, *};
use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{MAX_BASES_PER_TYPE, MAX_SYMBOL_BASES};

const HIERARCHY_EXTRACTOR: &str = "fixture.hierarchy";

fn symbol(kind: SymbolKind, name: &str) -> ExtractedSymbol {
    ExtractedSymbol {
        bases: Vec::new(),
        extension_receiver: None,
        value_type: None,
        param_min: None,
        param_max: None,
        type_arity: None,
        kind,
        name: name.to_owned(),
        container: None,
        range: ByteRange::new(0, 14).expect("range"),
        name_range: ByteRange::new(3, 9).expect("range"),
        parent: None,
    }
}

fn typed(name: &str, bases: &[&str]) -> ExtractedSymbol {
    ExtractedSymbol {
        bases: bases.iter().map(|base| (*base).to_owned()).collect(),
        ..symbol(SymbolKind::Class, name)
    }
}

fn method(name: &str, receiver: &str) -> ExtractedSymbol {
    ExtractedSymbol {
        extension_receiver: Some(receiver.to_owned()),
        ..symbol(SymbolKind::Method, name)
    }
}

fn cached(file: &FileRecord, symbols: Vec<ExtractedSymbol>) -> CachedExtraction {
    let mut extracted = definition(ByteRange::new(3, 9).expect("range"), None).expect("fixture");
    extracted.symbols = symbols;
    CachedExtraction::new(
        file.content_hash.expect("fixture digest"),
        HIERARCHY_EXTRACTOR.to_owned(),
        Language::CSharp,
        FIXTURE_SOURCE_LEN,
        ExtractionOutcome::Ok(extracted),
    )
}

#[test]
fn sanitizing_keeps_every_symbol_and_marks_dropped_bases_partial() {
    let file = record("source.cs", 14);
    let many: Vec<String> = (0..=MAX_BASES_PER_TYPE).map(|n| format!("B{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let mut wrong_kind = symbol(SymbolKind::Function, "free");
    wrong_kind.bases = vec!["Base".to_owned()];
    wrong_kind.extension_receiver = Some("T".to_owned());
    let result = cached(
        &file,
        vec![
            typed("Duplicates", &["A", "A", "B"]),
            typed("Invalid", &["A", "Bad\0"]),
            typed("TooMany", &many),
            method("Extend", "Item"),
            method("Invalid", "Bad\0"),
            wrong_kind,
        ],
    );

    let symbols = result.symbols();
    assert_eq!(symbols.len(), 6);
    assert_eq!(symbols[0].bases, ["A", "B"]);
    assert!(symbols[1].bases.is_empty());
    assert!(symbols[2].bases.is_empty());
    assert_eq!(symbols[3].extension_receiver.as_deref(), Some("Item"));
    assert_eq!(symbols[4].extension_receiver, None);
    assert!(symbols[5].bases.is_empty() && symbols[5].extension_receiver.is_none());
    assert_eq!(result.state(), ExtractionState::Partial);
    assert!(result.skipped_symbols() >= 2 + 65);
}

#[test]
fn bases_beyond_the_extraction_cap_are_truncated_and_marked_partial() {
    let file = record("source.cs", 14);
    let names: Vec<String> = (0..MAX_BASES_PER_TYPE).map(|n| format!("B{n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let types = MAX_SYMBOL_BASES / MAX_BASES_PER_TYPE + 1;
    let result = cached(
        &file,
        (0..types)
            .map(|n| typed(&format!("T{n}"), &names))
            .collect(),
    );

    let kept: usize = result
        .symbols()
        .iter()
        .map(|symbol| symbol.bases.len())
        .sum();
    assert_eq!(kept, MAX_SYMBOL_BASES);
    assert_eq!(result.symbols().len(), types);
    assert_eq!(result.state(), ExtractionState::Partial);
    assert_eq!(result.skipped_symbols() as usize, MAX_BASES_PER_TYPE);
}

#[test]
fn bases_and_extension_receivers_round_trip_through_both_definition_reads() -> Result<(), StoreError>
{
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let file = record("source.cs", 14);
    let extraction = cached(
        &file,
        vec![
            typed("Child", &["Base", "IFace"]),
            method("Extend", "Child"),
        ],
    );
    assert_eq!(extraction.state(), ExtractionState::Ok);
    store.publish_with_extractions(
        None,
        [record("source.cs", 14)],
        &[extraction],
        &HashSet::new(),
        &[HIERARCHY_EXTRACTOR],
    )?;
    store
        .read_calls(&[HIERARCHY_EXTRACTOR], QUERY_TIMEOUT, |snapshot| {
            let named = |name| SymbolQuery {
                name,
                ignore_case: false,
                kinds: &[],
            };
            let extend = snapshot
                .definitions(&named("Extend"), None, 10)?
                .definitions;
            let in_file = snapshot.file_definitions(&file.path, Language::CSharp, 10)?;
            assert_eq!(in_file.invalid, 0);
            let from_file = in_file
                .definitions
                .iter()
                .find(|d| d.symbol.name == "Extend");
            for definition in extend.iter().chain(from_file) {
                assert_eq!(definition.extension_receiver.as_deref(), Some("Child"));
                assert_eq!(definition.status, ExtractionState::Ok);
            }
            assert_eq!((extend.len(), in_file.definitions.len()), (1, 2));
            let child = &snapshot.definitions(&named("Child"), None, 10)?.definitions[0];
            assert_eq!(child.extension_receiver, None);
            assert_eq!(
                snapshot.type_bases(child.extraction_id, child.ordinal)?,
                ["Base", "IFace"]
            );
            Ok(())
        })?
        .expect("published snapshot");
    Ok(())
}

#[test]
fn extension_receiver_check_rejects_non_methods() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    publish_definition(&mut store)?;
    let insert = |kind: &str| {
        store.connection.execute(
            "INSERT INTO symbol (extraction_id, ordinal, kind, name, start_byte, end_byte,
                                 name_start, name_end, extension_receiver)
             SELECT extraction_id, 1, ?1, 'x', 0, 1, 0, 1, 'T' FROM symbol",
            [kind],
        )
    };
    assert!(insert("function").is_err());
    assert_eq!(insert("method")?, 1);
    Ok(())
}

const V4_FIXTURES: [receiver_type::Fixture; 2] = [
    (
        "source.cs",
        Language::CSharp,
        "rhumbly.treesitter.csharp/6",
        "class Child : Parent {}\nstatic class E { static void Add(this Child c) {} }",
    ),
    (
        "source.php",
        Language::Php,
        "rhumbly.treesitter.php/7",
        "<?php class Child extends Parent1 { use Mixin; }",
    ),
];

#[test]
fn populated_v4_migrates_and_reextraction_collects_old_rows_with_their_bases()
-> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    let files = seed_index(&path, &V4_FIXTURES, 4)?;
    let mut store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    store.connection.execute_batch(
        "INSERT INTO symbol (extraction_id, ordinal, kind, name, start_byte, end_byte,
                             name_start, name_end)
         SELECT id, 0, 'class', 'Old', 0, 5, 0, 3 FROM extraction;
         INSERT INTO symbol_base SELECT id, 0, 0, 'Legacy' FROM extraction;",
    )?;

    let mut cached = Vec::new();
    let mut current = Vec::new();
    for (file, (_, language, _, source)) in files.iter().zip(V4_FIXTURES) {
        let extractor = extractor_for(language);
        current.push(extractor.id().as_str());
        let extracted = extractor
            .extract(source.as_bytes(), &ExtractLimits::default())
            .expect("re-extract fixture");
        cached.push(CachedExtraction::new(
            file.content_hash.expect("fixture digest"),
            extractor.id().as_str().to_owned(),
            language,
            source.len(),
            ExtractionOutcome::Ok(extracted),
        ));
    }
    assert_eq!(
        current,
        ["rhumbly.treesitter.csharp/23", "rhumbly.treesitter.php/20"]
    );
    store.publish_with_extractions(None, files, &cached, &HashSet::new(), &current)?;

    let stored: Vec<(String, String)> = store
        .connection
        .prepare(
            "SELECT e.extractor, b.name FROM symbol_base b JOIN extraction e ON e.id = b.extraction_id
             ORDER BY e.extractor, b.position",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let expected = [
        ("rhumbly.treesitter.csharp/23", "Parent`0"),
        ("rhumbly.treesitter.php/20", "Parent1"),
        ("rhumbly.treesitter.php/20", "Mixin"),
    ];
    assert_eq!(
        stored,
        expected.map(|(extractor, name)| (extractor.to_owned(), name.to_owned()))
    );
    let receivers: Vec<Option<String>> = store
        .connection
        .prepare("SELECT extension_receiver FROM symbol WHERE name = 'Add'")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(receivers, [Some("Child`0".to_owned())]);
    assert_eq!(store.existing_extractions()?.len(), V4_FIXTURES.len());
    Ok(())
}
