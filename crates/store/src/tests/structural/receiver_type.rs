use super::*;
use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{ExtractedReference, ReceiverKind, ReferenceKind};
use rusqlite::params;

#[test]
fn hints_are_sanitized_and_round_trip_in_both_reference_reads() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let file = record("source.rs", 14);
    let mut extracted = definition(ByteRange::new(3, 9)?, None)?;
    let maximum = "é".repeat(1024);
    let oversized = "A".repeat(1025);
    let hints = [
        (ReceiverKind::Expression, "Service", Some("Service")),
        (ReceiverKind::Expression, &maximum, Some(maximum.as_str())),
        (ReceiverKind::Expression, "", None),
        (ReceiverKind::Expression, &oversized, None),
        (ReceiverKind::Expression, "Bad\0Type", None),
        (ReceiverKind::Expression, "Bad\u{85}Type", None),
        (ReceiverKind::SelfLike, "Service", None),
    ];
    for (receiver, hint, _) in hints {
        extracted.references.push(ExtractedReference {
            kind: ReferenceKind::Call,
            name: "target".to_owned(),
            qualifier: None,
            receiver,
            receiver_type: Some(hint.to_owned()),
            receiver_path: None,
            receiver_class: None,
            plain_scope: None,
            import_ordinal: None,
            argument_count: None,
            name_range: ByteRange::new(5, 11)?,
            range: ByteRange::new(3, 13)?,
            enclosing: Some(0),
        });
    }
    let cached = CachedExtraction::new(
        file.content_hash.expect("fixture digest"),
        FIXTURE_EXTRACTOR.to_owned(),
        Language::Rust,
        FIXTURE_SOURCE_LEN,
        ExtractionOutcome::Ok(extracted),
    );
    assert_eq!(cached.skipped_references(), 0);
    store.publish_with_extractions(None, [file], &[cached], &HashSet::new(), CURRENT_EXTRACTORS)?;
    store
        .read_calls(CURRENT_EXTRACTORS, QUERY_TIMEOUT, |snapshot| {
            let named = snapshot.references("target", false, None, 10)?;
            let by_extraction = snapshot.by_extraction(named.sites[0].extraction_id, 10)?;
            assert_eq!(named.invalid + by_extraction.invalid, 0);
            assert_eq!(named.sites.len(), hints.len());
            assert_eq!(by_extraction.references.len(), hints.len());
            for ((site, reference), (receiver, _, expected)) in
                named.sites.iter().zip(&by_extraction.references).zip(hints)
            {
                assert_eq!(
                    (site.reference.receiver, reference.receiver),
                    (receiver, receiver)
                );
                assert_eq!(site.reference.receiver_type.as_deref(), expected);
                assert_eq!(reference.receiver_type.as_deref(), expected);
            }
            Ok(())
        })?
        .expect("published snapshot");
    Ok(())
}

pub(super) type Fixture = (&'static str, Language, &'static str, &'static str);

const FIXTURES: [Fixture; 3] = [
    (
        "source.rs",
        Language::Rust,
        "rhumbly.treesitter.rust/6",
        "fn run(x: Service) { x.target(); }",
    ),
    (
        "source.cs",
        Language::CSharp,
        "rhumbly.treesitter.csharp/5",
        "class Use { void Run(Service x) { x.target(); } }",
    ),
    (
        "source.php",
        Language::Php,
        "rhumbly.treesitter.php/6",
        "<?php function run(Service $x) { $x->target(); }",
    ),
];

#[test]
fn populated_v3_migrates_and_reextraction_retires_old_extractor_rows() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    let files = seed_index(&path, &FIXTURES, 3)?;
    let mut store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    let old = FIXTURES.map(|(_, _, extractor, _)| extractor);
    assert_hints(&mut store, &old, None)?;

    let mut cached = Vec::new();
    let mut current = Vec::new();
    for (file, (_, language, _, source)) in files.iter().zip(FIXTURES) {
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
    store.publish_with_extractions(None, files, &cached, &HashSet::new(), &current)?;
    assert_hints(&mut store, &current, Some("Service"))?;
    let remaining = store.existing_extractions()?;
    assert_eq!(remaining.len(), FIXTURES.len());
    assert!(
        remaining
            .iter()
            .all(|(_, extractor)| current.contains(&extractor.as_str()))
    );
    Ok(())
}

fn assert_hints(store: &mut Store, ids: &[&str], hint: Option<&str>) -> Result<(), StoreError> {
    store
        .read_calls(ids, QUERY_TIMEOUT, |snapshot| {
            let calls = snapshot.references("target", false, None, 10)?;
            assert_eq!(calls.invalid, 0);
            assert_eq!(calls.sites.len(), FIXTURES.len());
            for site in calls.sites {
                // C# hints keep their generic arity.
                let expected = hint.map(|hint| match site.language {
                    Language::CSharp => format!("{hint}`0"),
                    _ => hint.to_owned(),
                });
                assert_eq!(site.reference.receiver_type, expected);
            }
            Ok(())
        })?
        .expect("published snapshot");
    Ok(())
}

/// Builds a populated database at schema `version` (3 through 7) holding one call per fixture.
pub(super) fn seed_index(
    path: &Path,
    fixtures: &[Fixture],
    version: u32,
) -> Result<Vec<FileRecord>, StoreError> {
    create_v1_index(path)?;
    let connection = Connection::open(path)?;
    connection.execute_batch(&format!(
        "DELETE FROM file; UPDATE generation SET file_count = {};",
        fixtures.len()
    ))?;
    let mut files = Vec::new();
    for (index, (path, _, _, source)) in fixtures.iter().copied().enumerate() {
        let mut file = record(path, u64::try_from(source.len())?);
        let hash = ContentHash::new([u8::try_from(index)?; 32]);
        file.content_hash = Some(hash);
        connection.execute(
            "INSERT INTO file VALUES (4, ?1, ?2, 10, ?3, 'hashed')",
            params![path, i64::try_from(file.size)?, hash.as_bytes()],
        )?;
        files.push(file);
    }
    connection.execute_batch(include_str!(
        "../../../migrations/0002_structural_symbols.sql"
    ))?;
    connection.execute_batch(include_str!("../../../migrations/0003_call_sites.sql"))?;
    if version >= 4 {
        connection.execute_batch(include_str!("../../../migrations/0004_receiver_type.sql"))?;
    }
    if version >= 5 {
        connection.execute_batch(include_str!("../../../migrations/0005_type_hierarchy.sql"))?;
    }
    if version >= 6 {
        connection.execute_batch(include_str!("../../../migrations/0006_value_types.sql"))?;
    }
    if version >= 7 {
        connection.execute_batch(include_str!("../../../migrations/0007_arity.sql"))?;
    }
    connection.pragma_update(None, "user_version", version)?;
    for (file, (_, language, extractor, _)) in files.iter().zip(fixtures.iter().copied()) {
        let hash = file.content_hash.expect("fixture digest");
        connection.execute(
            "INSERT INTO extraction (content_id, extractor, language, status, reference_count)
             SELECT id, ?2, ?3, 'ok', 1 FROM content WHERE hash = ?1",
            params![hash.as_bytes(), extractor, language.as_str()],
        )?;
    }
    connection.execute_batch(
        "INSERT INTO reference (extraction_id, ordinal, kind, receiver, name,
                                start_byte, end_byte, name_start, name_end)
         SELECT id, 0, 'call', 'expression', 'target', 0, 8, 0, 6 FROM extraction;",
    )?;
    Ok(files)
}
