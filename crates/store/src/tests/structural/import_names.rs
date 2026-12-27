use super::{
    receiver_type::{Fixture, seed_index},
    *,
};
use crate::{ImportNames, StoredImportName};
use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{
    ByteRange, ExtractedImportName, ExtractedReference, Extraction, Language, MAX_IMPORT_NAMES,
    PlainScope, ReceiverKind, ReferenceKind, RelativePath,
};
use rusqlite::{Connection, params};

fn publish_source(
    store: &mut Store,
    path: &str,
    language: Language,
    source: &str,
    mutate: impl FnOnce(&mut Extraction),
) -> Result<(), StoreError> {
    let mut file = record(path, u64::try_from(source.len())?);
    let mut digest = [0u8; 32];
    for (index, byte) in path.bytes().chain(source.bytes().take(64)).enumerate() {
        digest[index % 32] ^= byte.wrapping_add(index as u8);
    }
    let hash = ContentHash::new(digest);
    file.content_hash = Some(hash);
    let extractor = extractor_for(language);
    let mut extraction = extractor
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract fixture");
    mutate(&mut extraction);
    let cached = CachedExtraction::new(
        hash,
        extractor.id().as_str().to_owned(),
        language,
        source.len(),
        ExtractionOutcome::Ok(extraction),
    );
    let current = [extractor.id().as_str()];
    store.publish_with_extractions(None, [file], &[cached], &HashSet::new(), &current)?;
    Ok(())
}

fn seed_schema_13(path: &Path, fixtures: &[Fixture]) -> Result<Vec<FileRecord>, StoreError> {
    let files = seed_index(path, fixtures, 7)?;
    let connection = Connection::open(path)?;
    for (version, sql) in [
        (
            8u32,
            include_str!("../../../migrations/0008_type_arity.sql"),
        ),
        (
            9,
            include_str!("../../../migrations/0009_semantic_edges.sql"),
        ),
        (
            10,
            include_str!("../../../migrations/0010_import_facts.sql"),
        ),
        (
            11,
            include_str!("../../../migrations/0011_observations.sql"),
        ),
        (
            12,
            include_str!("../../../migrations/0012_receiver_class.sql"),
        ),
        (13, include_str!("../../../migrations/0013_plain_scope.sql")),
    ] {
        connection.execute_batch(sql)?;
        connection.pragma_update(None, "user_version", version)?;
    }
    Ok(files)
}

#[test]
fn import_names_and_ordinals_round_trip_through_store() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let source = "import { f } from './x';\nimport * as u from './u';\nf();\nu.g();\n";
    publish_source(
        &mut store,
        "src/app.ts",
        Language::TypeScript,
        source,
        |_| {},
    )?;

    let extractor = [extractor_for(Language::TypeScript).id().as_str()];
    let (loaded, missing, by_ref, by_ext, by_file) = store
        .read_calls_with_deadline(&extractor, QUERY_TIMEOUT, |snapshot| {
            let path = RelativePath::new("src/app.ts")?;
            let absent = RelativePath::new("src/missing.ts")?;
            let loaded = snapshot.import_names(&path)?;
            let missing = snapshot.import_names(&absent)?;
            let refs = snapshot.references("f", false, Some(Language::TypeScript), 10)?;
            assert_eq!(refs.sites.len(), 1);
            let ext = snapshot.by_extraction(refs.sites[0].extraction_id, 10)?;
            let file_refs = snapshot.file_references(&path, Language::TypeScript, 10)?;
            Ok((
                loaded,
                missing,
                refs.sites[0].reference.import_ordinal,
                ext.references
                    .iter()
                    .map(|r| (r.name.clone(), r.import_ordinal))
                    .collect::<Vec<_>>(),
                file_refs
                    .references
                    .iter()
                    .map(|r| (r.name.clone(), r.import_ordinal))
                    .collect::<Vec<_>>(),
            ))
        })?
        .expect("published snapshot");

    assert_eq!(missing, None);
    let loaded = loaded.expect("import names for src/app.ts");
    assert!(loaded.complete);
    assert_eq!(loaded.rows.len(), 2);
    assert_eq!(loaded.rows[0].ordinal, 0);
    assert_eq!(loaded.rows[0].local.as_deref(), Some("f"));
    assert_eq!(loaded.rows[0].imported, "f");
    assert_eq!(loaded.rows[0].module.as_deref(), Some("./x"));
    assert_eq!(loaded.rows[1].ordinal, 1);
    assert_eq!(loaded.rows[1].local.as_deref(), Some("u"));
    assert_eq!(loaded.rows[1].imported, "*");
    assert_eq!(loaded.rows[1].module.as_deref(), Some("./u"));
    assert_eq!(by_ref, Some(0));
    assert_eq!(
        by_ext,
        vec![("f".to_owned(), Some(0)), ("g".to_owned(), Some(1))]
    );
    assert_eq!(by_file, by_ext);

    let stale = store
        .read_calls_with_deadline(
            &["rhumbly.treesitter.typescript/3"],
            QUERY_TIMEOUT,
            |snapshot| snapshot.import_names(&RelativePath::new("src/app.ts")?),
        )?
        .expect("published snapshot");
    assert_eq!(stale, None);
    Ok(())
}

fn call_ref(
    name: &str,
    plain_scope: Option<PlainScope>,
    import_ordinal: Option<u32>,
) -> ExtractedReference {
    ExtractedReference {
        kind: ReferenceKind::Call,
        name: name.to_owned(),
        qualifier: None,
        receiver: ReceiverKind::None,
        receiver_type: None,
        receiver_path: None,
        receiver_class: None,
        plain_scope,
        import_ordinal,
        argument_count: None,
        name_range: ByteRange::new(0, 1).expect("range"),
        range: ByteRange::new(0, 3).expect("range"),
        enclosing: None,
    }
}

fn import_row(
    local: Option<&str>,
    imported: &str,
    module: Option<&str>,
    end: u64,
) -> ExtractedImportName {
    ExtractedImportName {
        local: local.map(str::to_owned),
        exported: None,
        imported: imported.to_owned(),
        module: module.map(str::to_owned),
        range: ByteRange::new(0, end).expect("range"),
    }
}

#[test]
fn invalid_rows_are_dropped_and_pointing_ordinals_cleared_without_failing_publish()
-> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let source = "import { f } from './x';\nf();\n";
    publish_source(&mut store, "a.ts", Language::TypeScript, source, |ext| {
        ext.import_names = vec![
            import_row(Some("*"), "bad", Some("./bad"), 5),
            import_row(Some("f"), "f", Some("./x"), 10),
            import_row(Some("bad_nul"), "a\0b", Some("./n"), 5),
        ];
        ext.import_names_complete = true;
        ext.references = vec![
            call_ref("dropped_ref", None, Some(0)),
            call_ref("kept_ref", None, Some(1)),
            call_ref("plain_conflict", Some(PlainScope::File), Some(1)),
            call_ref("dangling", None, Some(99)),
        ];
    })?;

    let extractor = [extractor_for(Language::TypeScript).id().as_str()];
    let (loaded, refs) = store
        .read_calls_with_deadline(&extractor, QUERY_TIMEOUT, |snapshot| {
            let path = RelativePath::new("a.ts")?;
            let loaded = snapshot.import_names(&path)?;
            let refs = snapshot.file_references(&path, Language::TypeScript, 10)?;
            Ok((loaded, refs))
        })?
        .expect("published snapshot");

    let expected = ImportNames {
        rows: vec![StoredImportName {
            ordinal: 0,
            local: Some("f".to_owned()),
            exported: None,
            imported: "f".to_owned(),
            module: Some("./x".to_owned()),
            range: ByteRange::new(0, 10)?,
        }],
        complete: false,
    };
    assert_eq!(loaded, Some(expected));
    let ordinals: Vec<_> = refs
        .references
        .iter()
        .map(|r| (r.name.as_str(), r.import_ordinal))
        .collect();
    assert_eq!(
        ordinals,
        vec![
            ("dropped_ref", None),
            ("kept_ref", Some(0)),
            ("plain_conflict", None),
            ("dangling", None),
        ]
    );
    Ok(())
}

#[test]
fn five_thousand_imports_and_empty_specifier_publish_cleanly() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let mut many = String::new();
    for i in 0..5_000 {
        many.push_str(&format!("import {{ f{i} }} from './m{i}';\n"));
    }
    publish_source(&mut store, "many.ts", Language::TypeScript, &many, |_| {})?;

    let extractor = [extractor_for(Language::TypeScript).id().as_str()];
    let loaded = store
        .read_calls_with_deadline(&extractor, QUERY_TIMEOUT, |snapshot| {
            snapshot.import_names(&RelativePath::new("many.ts")?)
        })?
        .expect("snapshot")
        .expect("many.ts");
    assert_eq!(loaded.rows.len(), MAX_IMPORT_NAMES);
    assert!(!loaded.complete);

    let mixed = "import { good } from './ok';\nimport bad from '';\n";
    publish_source(&mut store, "mixed.ts", Language::TypeScript, mixed, |_| {})?;
    let loaded = store
        .read_calls_with_deadline(&extractor, QUERY_TIMEOUT, |snapshot| {
            snapshot.import_names(&RelativePath::new("mixed.ts")?)
        })?
        .expect("snapshot")
        .expect("mixed.ts");
    assert_eq!(loaded.rows.len(), 1);
    assert_eq!(loaded.rows[0].local.as_deref(), Some("good"));
    assert!(!loaded.complete);
    Ok(())
}

#[test]
fn schema_13_migrates_to_14_and_enforces_check_constraints() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let fixtures: [Fixture; 1] = [(
        "app.ts",
        Language::TypeScript,
        "rhumbly.treesitter.typescript/3",
        "import { f } from './x';\nf();\n",
    )];
    let _files = seed_schema_13(&path, &fixtures)?;
    let store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, 14);

    let (complete, ordinal): (i64, Option<i64>) = store.connection.query_row(
        "SELECT e.import_names_complete, r.import_ordinal
         FROM extraction e JOIN reference r ON r.extraction_id = e.id",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(complete, 0);
    assert_eq!(ordinal, None);

    let ext_id: i64 =
        store
            .connection
            .query_row("SELECT id FROM extraction LIMIT 1", [], |row| row.get(0))?;
    assert!(
        store
            .connection
            .execute(
                "INSERT INTO import_name VALUES (?1, 0, '*', NULL, 'a', './x', 0, 1)",
                params![ext_id],
            )
            .is_err(),
        "local = '*' must fail CHECK"
    );
    assert!(
        store
            .connection
            .execute(
                "INSERT INTO import_name VALUES (?1, 0, NULL, NULL, 'a', './x', 0, 1)",
                params![ext_id],
            )
            .is_err(),
        "both local and exported NULL must fail CHECK"
    );
    assert!(
        store
            .connection
            .execute("UPDATE reference SET import_ordinal = 4096", [],)
            .is_err(),
        "import_ordinal >= 4096 must fail CHECK"
    );
    Ok(())
}
