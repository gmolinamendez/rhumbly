use super::{
    receiver_type::{Fixture, seed_index},
    *,
};
use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Extraction, PlainScope, ReceiverKind, ReferenceKind};

const RUST_FIXTURE: [Fixture; 1] = [(
    "entry.rs",
    Language::Rust,
    "rhumbly.treesitter.rust/12",
    "fn helper() -> i32 { 1 }\nfn caller() -> i32 { helper() }\n",
)];

const GO_FIXTURE: [Fixture; 1] = [(
    "pkg/a.go",
    Language::Go,
    "rhumbly.treesitter.go/2",
    "package pkg\nfunc caller() int { return helper() }\n",
)];

fn stored_scope(store: &Store) -> Result<Option<String>, StoreError> {
    Ok(store.connection.query_row(
        "SELECT plain_scope FROM reference WHERE plain_scope IS NOT NULL
         UNION ALL SELECT NULL LIMIT 1",
        [],
        |row| row.get(0),
    )?)
}

fn publish(
    store: &mut Store,
    fixture: Fixture,
    files: Vec<FileRecord>,
    change: impl FnOnce(&mut Extraction),
) -> Result<(), StoreError> {
    let (_, language, _, source) = fixture;
    let extractor = extractor_for(language);
    let mut extraction = extractor
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("fixture extraction");
    change(&mut extraction);
    let cached = CachedExtraction::new(
        files[0].content_hash.expect("fixture digest"),
        extractor.id().as_str().to_owned(),
        language,
        source.len(),
        ExtractionOutcome::Ok(extraction),
    );
    let current = [extractor.id().as_str()];
    store.publish_with_extractions(None, files, &[cached], &HashSet::new(), &current)?;
    Ok(())
}

#[test]
fn an_older_index_gains_plain_scope_when_reextracted_and_enforces_check() -> Result<(), StoreError>
{
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let files = seed_index(&path, &RUST_FIXTURE, 6)?;
    let mut store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    assert_eq!(stored_scope(&store)?, None);

    publish(&mut store, RUST_FIXTURE[0], files, |_| {})?;

    assert_eq!(stored_scope(&store)?.as_deref(), Some("file"));

    let extractor = [extractor_for(Language::Rust).id().as_str()];
    let (by_ref, by_ext) = store
        .read_calls_with_deadline(&extractor, QUERY_TIMEOUT, |snapshot| {
            let refs = snapshot.references("helper", false, Some(Language::Rust), 10)?;
            assert_eq!(refs.sites.len(), 1);
            let extraction = snapshot.by_extraction(refs.sites[0].extraction_id, 10)?;
            assert_eq!(extraction.references.len(), 1);
            Ok((
                refs.sites[0].reference.plain_scope,
                extraction.references[0].plain_scope,
            ))
        })?
        .expect("published snapshot");
    assert_eq!(by_ref, Some(PlainScope::File));
    assert_eq!(by_ext, Some(PlainScope::File));

    let bad_label = store
        .connection
        .execute("UPDATE reference SET plain_scope = 'other'", []);
    assert!(bad_label.is_err(), "unknown plain_scope must fail CHECK");
    let non_plain = store
        .connection
        .execute("UPDATE reference SET receiver = 'path'", []);
    assert!(non_plain.is_err(), "plain_scope requires receiver = 'none'");
    let not_a_call = store
        .connection
        .execute("UPDATE reference SET kind = 'macro_call'", []);
    assert!(not_a_call.is_err(), "plain_scope requires kind = 'call'");
    Ok(())
}

#[test]
fn an_unknown_stored_scope_reads_as_unproven() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let files = seed_index(&path, &RUST_FIXTURE, 6)?;
    let mut store = Store::open(&path)?;
    publish(&mut store, RUST_FIXTURE[0], files, |_| {})?;
    store.connection.execute_batch(
        "PRAGMA ignore_check_constraints = ON;
         UPDATE reference SET plain_scope = 'other';",
    )?;

    let extractor = [extractor_for(Language::Rust).id().as_str()];
    let scan = store
        .read_calls_with_deadline(&extractor, QUERY_TIMEOUT, |snapshot| {
            snapshot.references("helper", false, Some(Language::Rust), 10)
        })?
        .expect("published snapshot");

    assert_eq!(scan.invalid, 0);
    assert_eq!(scan.sites.len(), 1, "the call itself is intact");
    assert_eq!(scan.sites[0].reference.plain_scope, None);
    Ok(())
}

#[test]
fn go_package_scope_round_trips_through_store() -> Result<(), StoreError> {
    let directory = tempdir().expect("db directory");
    let path = directory.path().join("index.sqlite");
    let files = seed_index(&path, &GO_FIXTURE, 6)?;
    let mut store = Store::open(&path)?;

    publish(&mut store, GO_FIXTURE[0], files, |_| {})?;

    assert_eq!(stored_scope(&store)?.as_deref(), Some("package"));
    let extractor = [extractor_for(Language::Go).id().as_str()];
    let scope = store
        .read_calls_with_deadline(&extractor, QUERY_TIMEOUT, |snapshot| {
            let refs = snapshot.references("helper", false, Some(Language::Go), 10)?;
            Ok(refs.sites[0].reference.plain_scope)
        })?
        .expect("published snapshot");
    assert_eq!(scope, Some(PlainScope::Package));
    Ok(())
}

#[test]
fn invalid_plain_scope_is_dropped_without_losing_the_call() -> Result<(), StoreError> {
    type Mutator = fn(&mut rhumbly_core::ExtractedReference);
    let cases: [(&str, Mutator); 3] = [
        ("package on rust", |r| {
            r.plain_scope = Some(PlainScope::Package);
        }),
        ("non-none receiver", |r| {
            r.receiver = ReceiverKind::Expression;
            r.plain_scope = Some(PlainScope::File);
        }),
        ("macro call kind", |r| {
            r.kind = ReferenceKind::MacroCall;
            r.plain_scope = Some(PlainScope::File);
        }),
    ];
    for (label, mutate) in cases {
        let directory = tempdir().expect("db directory");
        let path = directory.path().join("index.sqlite");
        let files = seed_index(&path, &RUST_FIXTURE, 6)?;
        let mut store = Store::open(&path)?;

        publish(&mut store, RUST_FIXTURE[0], files, |extraction| {
            mutate(&mut extraction.references[0]);
        })?;

        assert_eq!(stored_scope(&store)?, None, "{label}");
        let count: i64 =
            store
                .connection
                .query_row("SELECT COUNT(*) FROM reference", [], |row| row.get(0))?;
        assert_eq!(count, 1, "call must not be dropped for {label}");
    }
    Ok(())
}
