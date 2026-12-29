use super::*;
use crate::{FileRecord, FileState};
use rhumbly_core::Revision;
use tempfile::tempdir_in;

fn secure_tempdir() -> tempfile::TempDir {
    let parent = std::env::var_os("RHUMBLY_TEST_SECURE_TOOL_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .or_else(|| std::env::var_os("USERPROFILE"))
        .expect("set RHUMBLY_TEST_SECURE_TOOL_DIR, HOME or USERPROFILE to a trusted directory");
    tempdir_in(parent).expect("create trusted observation fixture")
}

fn file(hash: [u8; 32]) -> FileRecord {
    FileRecord {
        path: RelativePath::new("src/main.rs").expect("valid fixture path"),
        size: 12,
        mtime_ns: 1,
        content_hash: Some(ContentHash::new(hash)),
        file_state: FileState::Hashed,
    }
}

fn unrelated_file() -> FileRecord {
    FileRecord {
        path: RelativePath::new("src/other.rs").expect("valid fixture path"),
        size: 12,
        mtime_ns: 2,
        content_hash: Some(ContentHash::new([2; 32])),
        file_state: FileState::Hashed,
    }
}

fn observation() -> ObservationInput {
    ObservationInput {
        span_id: "span-1".to_owned(),
        parent_span_id: None,
        span_name: "run".to_owned(),
        source_id: Some("src/main.rs:0:12".to_owned()),
        target_id: None,
        file_path: Some(RelativePath::new("src/main.rs").expect("valid fixture path")),
        file_hash: Some(ContentHash::new([1; 32])),
        byte_range: Some((0, 12)),
        line: Some(1),
        certainty: "inferred",
        extractor: "rhumbly.trace.otlp-json/1".to_owned(),
        first_seen_ns: 10,
        last_seen_ns: 20,
        redactions: 1,
    }
}

#[test]
fn observations_are_separate_and_stale_after_file_hash_changes() -> Result<(), StoreError> {
    let directory = secure_tempdir();
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let first = store.publish_generation(None, [file([1; 32])])?;
    let trace_digest = [7; 32];
    let first_ingest =
        store.record_observations(first, "trace.json", &trace_digest, &[observation()])?;
    let duplicate =
        store.record_observations(first, "trace.json", &trace_digest, &[observation()])?;
    assert_eq!(first_ingest.recorded, 1);
    assert!(!first_ingest.already_ingested);
    assert_eq!(duplicate.recorded, 0);
    assert!(duplicate.already_ingested);
    let mut unmapped_hash = observation();
    unmapped_hash.span_id = "span-2".to_owned();
    unmapped_hash.file_hash = None;
    store.record_observations(first, "trace.json", &[8; 32], &[unmapped_hash])?;

    let listed = store.list_observations(10)?;
    assert_eq!(listed.observations.len(), 2);
    let mapped = listed
        .observations
        .iter()
        .find(|row| row.span_id == "span-1")
        .expect("mapped row");
    assert_eq!(mapped.span_count, 1);
    assert!(!mapped.stale);
    assert!(
        listed
            .observations
            .iter()
            .find(|row| row.span_id == "span-2")
            .expect("row without file hash")
            .stale
    );

    let revision = Revision::new("1234567890abcdef1234567890abcdef12345678")?;
    let second = store.publish_generation(Some(&revision), [file([1; 32]), unrelated_file()])?;
    let carried = store.list_observations(10)?;
    let mapped = carried
        .observations
        .iter()
        .find(|row| row.span_id == "span-1")
        .expect("mapped row carried forward");
    assert_eq!(mapped.snapshot_id, second);
    assert!(!mapped.stale);

    store.publish_generation(Some(&revision), [file([2; 32])])?;
    let listed = store.list_observations(10)?;
    assert!(listed.observations.iter().all(|row| row.stale));
    Ok(())
}

#[test]
fn observations_cannot_be_recorded_for_an_inactive_generation() -> Result<(), StoreError> {
    let directory = secure_tempdir();
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let first = store.publish_generation(None, [file([1; 32])])?;
    let second = store.publish_generation(None, [file([1; 32]), unrelated_file()])?;

    let error = store
        .record_observations(first, "late.json", &[9; 32], &[observation()])
        .expect_err("inactive generation must reject late trace rows");
    assert!(matches!(
        error,
        StoreError::InactiveObservationGeneration {
            requested,
            published: Some(published)
        } if requested == first && published == second
    ));
    assert!(store.list_observations(10)?.observations.is_empty());
    Ok(())
}

#[test]
fn observation_constraints_reject_unscoped_hashes_and_oversized_ids() -> Result<(), StoreError> {
    let directory = secure_tempdir();
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let generation = store.publish_generation(None, [file([1; 32])])?;

    let mut unscoped = observation();
    unscoped.file_path = None;
    assert!(matches!(
        store.record_observations(generation, "trace.json", &[1; 32], &[unscoped]),
        Err(StoreError::Sqlite(_))
    ));

    let mut oversized = observation();
    oversized.source_id = Some("x".repeat(4_097));
    assert!(matches!(
        store.record_observations(generation, "trace.json", &[2; 32], &[oversized]),
        Err(StoreError::Sqlite(_))
    ));
    Ok(())
}

#[test]
fn recording_observations_enforces_the_per_snapshot_row_cap() -> Result<(), StoreError> {
    let directory = secure_tempdir();
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let generation = store.publish_generation(None, [])?;
    store.connection.execute(
        "WITH RECURSIVE seq(n) AS (
             SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < ?1
         )
         INSERT INTO observation (
             snapshot_id, evidence_kind, kind, extractor, trace_source, trace_digest,
             span_id, span_name, certainty, span_count, first_seen_ns, last_seen_ns, redactions
         )
         SELECT ?2, 'observed_runtime', 'span', 'rhumbly.trace.otlp-json/1', 'seed',
                zeroblob(32), printf('%x', n), 'run', 'unresolved', 1, n, n, 0
         FROM seq",
        rusqlite::params![i64::try_from(MAX_OBSERVATIONS_PER_SNAPSHOT)?, generation],
    )?;

    assert!(matches!(
        store.record_observations(generation, "next.json", &[9; 32], &[observation()]),
        Err(StoreError::ObservationLimit)
    ));
    Ok(())
}
