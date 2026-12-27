use super::{receiver_type::seed_index, *};
use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::Certainty;

#[test]
fn schema_nine_migrates_and_import_facts_follow_extraction_lifetime()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("index.sqlite");
    let source = "use crate::tools as t;";
    let extractor = extractor_for(Language::Rust);
    let current = [extractor.id().as_str()];
    let legacy = ["rhumbly.treesitter.rust/11"];
    let fixtures = [("lib.rs", Language::Rust, legacy[0], source)];
    let files = seed_index(&path, &fixtures, 7)?;
    {
        let connection = Connection::open(&path)?;
        connection.execute_batch(include_str!("../../../migrations/0008_type_arity.sql"))?;
        connection.execute_batch(include_str!("../../../migrations/0009_semantic_edges.sql"))?;
        connection.pragma_update(None, "user_version", 9)?;
    }
    let mut store = Store::open(&path)?;
    assert_eq!(schema_version(&store.connection)?, SCHEMA_VERSION);
    assert_eq!(store.existing_extractions()?.len(), 1);
    let hash = files[0].content_hash.ok_or("fixture hash missing")?;
    let cache = CachedExtraction::new(
        hash,
        current[0].to_owned(),
        Language::Rust,
        source.len(),
        ExtractionOutcome::Ok(extractor.extract(source.as_bytes(), &ExtractLimits::default())?),
    );
    store.publish_with_extractions(None, files, &[cache], &HashSet::new(), &current)?;
    let facts = store
        .read_calls(&current, QUERY_TIMEOUT, |snapshot| {
            let mut imports = Vec::new();
            snapshot.visit_imports::<StoreError>(usize::MAX, |fact| {
                imports.push(fact);
                Ok(true)
            })?;
            Ok(imports)
        })?
        .ok_or("snapshot missing")?;
    assert_eq!(facts.len(), 1);
    let fact = &facts[0];
    assert_eq!(fact.target, "crate::tools");
    assert_eq!(fact.alias.as_deref(), Some("t"));
    assert_eq!(fact.certainty, Certainty::Explicit);
    assert_eq!(fact.file_hash, hash);
    assert_eq!(fact.extractor, current[0]);
    assert_eq!(
        &source[fact.range.start() as usize..fact.range.end() as usize],
        "crate::tools as t"
    );

    assert!(
        store
            .connection
            .execute("UPDATE import_fact SET certainty='inferred'", [])
            .is_err()
    );
    assert!(
        store
            .connection
            .execute("UPDATE import_fact SET extractor='unknown'", [])
            .is_err()
    );
    store
        .connection
        .execute("DELETE FROM extraction WHERE extractor = ?1", current)?;
    let count: i64 = store
        .connection
        .query_row("SELECT count(*) FROM import_fact", [], |row| row.get(0))?;
    assert_eq!(count, 0);
    Ok(())
}
