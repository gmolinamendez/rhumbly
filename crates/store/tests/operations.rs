#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{num::NonZeroU32, path::Path};

use rhumbly_core::RelativePath;
use rhumbly_store::{FileRecord, FileState, GcOptions, Store};
use rusqlite::{Connection, FileControl};
use tempfile::tempdir;

fn fixture_connection(database: &Path) -> Connection {
    let connection = Connection::open(database).expect("open fixture database");
    connection
        .file_control(Some("main"), FileControl::PersistWal(&mut 1))
        .expect("preserve Rhumbly WAL sidecars");
    connection
}

fn generation_counts(database: &Path) -> (i64, i64) {
    fixture_connection(database)
        .query_row(
            "SELECT (SELECT count(*) FROM generation), (SELECT count(*) FROM file)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read generation and file counts")
}

#[test]
fn gc_previews_then_removes_only_generations_outside_retention() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path().canonicalize().expect("canonical root");
    let database = root.join("index.sqlite");
    let mut store = Store::open(&database).expect("initialize store");
    store
        .bind_root(root.to_str().expect("UTF-8 root"))
        .expect("bind root");
    let active = store
        .publish_generation(
            None,
            [FileRecord {
                path: RelativePath::new("active.rs").expect("relative path"),
                size: 1,
                mtime_ns: 0,
                content_hash: None,
                file_state: FileState::Oversized,
            }],
        )
        .expect("publish active generation");
    drop(store);
    // Seed older inactive rows to verify retention ordering.
    let fixture = fixture_connection(&database);
    fixture
        .execute_batch(
            "INSERT INTO generation(id, created_at_ms, file_count) VALUES (10, 1, 1), (11, 2, 1);
         INSERT INTO file(generation_id, path, size, mtime_ns, file_state)
             VALUES (10, 'old.rs', 1, 0, 'oversized'), (11, 'recent.rs', 1, 0, 'oversized');",
        )
        .expect("seed two inactive generations");
    drop(fixture);
    let options = GcOptions {
        keep_generations: NonZeroU32::new(2).expect("nonzero retention"),
        vacuum: false,
        dry_run: true,
    };

    let preview = Store::gc(&database, &root, options).expect("preview GC");
    assert_eq!((preview.generations, preview.file_rows), (1, 1));
    assert_eq!(generation_counts(&database), (3, 3));

    let mut reader = fixture_connection(&database);
    let snapshot = reader.transaction().expect("begin read transaction");
    let snapshot_count = || {
        snapshot
            .query_row("SELECT count(*) FROM generation", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("read pinned generation count")
    };
    assert_eq!(snapshot_count(), 3);

    let applied = Store::gc(
        &database,
        &root,
        GcOptions {
            dry_run: false,
            ..options
        },
    )
    .expect("apply GC");
    assert_eq!((applied.generations, applied.file_rows), (1, 1));
    assert_eq!(generation_counts(&database), (2, 2));
    assert_eq!(
        snapshot_count(),
        3,
        "GC preserves the concurrent reader's snapshot"
    );
    drop(snapshot);
    drop(reader);
    let fixture = fixture_connection(&database);
    let (published, retained): (i64, i64) = fixture
        .query_row(
            "SELECT (SELECT generation_id FROM published), (SELECT max(id) FROM generation)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read retained generations");
    assert_eq!((published, retained), (active, 11));
    drop(fixture);
    let mut reader = Store::open_existing(&database).expect("open pruned index read-only");
    let (generation, files) = reader
        .published_snapshot()
        .expect("read published snapshot")
        .expect("active snapshot remains available");
    assert_eq!(generation.id, active);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path.as_str(), "active.rs");
}

#[cfg(unix)]
#[test]
fn operations_refuse_a_database_symlink() {
    use std::os::unix::fs::symlink;

    use rhumbly_store::HealthStatus;

    let directory = tempdir().expect("create workspace");
    let root = directory.path().canonicalize().expect("canonical root");
    let target = root.join("target.sqlite");
    let alias = root.join("index.sqlite");
    let mut store = Store::open(&target).expect("initialize target store");
    store
        .bind_root(root.to_str().expect("UTF-8 root"))
        .expect("bind root");
    store.publish_generation(None, []).expect("publish target");
    drop(store);
    symlink(&target, &alias).expect("link index path to target");

    assert_eq!(Store::doctor(&alias, &root).status, HealthStatus::Unhealthy);
    assert!(Store::gc(&alias, &root, GcOptions::default()).is_err());
    assert!(alias.is_symlink());
    assert_eq!(Store::doctor(&target, &root).status, HealthStatus::Healthy);
}

#[test]
fn doctor_reports_a_missing_core_table_even_when_the_schema_version_matches() {
    use rhumbly_store::HealthStatus;

    let directory = tempdir().expect("create workspace");
    let root = directory.path().canonicalize().expect("canonical root");
    let database = root.join("index.sqlite");
    let mut store = Store::open(&database).expect("initialize store");
    store
        .bind_root(root.to_str().expect("UTF-8 root"))
        .expect("bind root");
    store.publish_generation(None, []).expect("publish index");
    drop(store);
    let fixture = fixture_connection(&database);
    fixture
        .execute_batch("DROP TABLE file")
        .expect("remove a core table");
    drop(fixture);

    let report = Store::doctor(&database, &root);

    assert_eq!(report.status, HealthStatus::Unhealthy);
}

#[test]
fn missing_import_name_table_is_refused_by_doctor_gc_and_read_only_open() {
    use rhumbly_store::{HealthStatus, StoreError};

    let directory = tempdir().expect("create workspace");
    let root = directory.path().canonicalize().expect("canonical root");
    let database = root.join("index.sqlite");
    let mut store = Store::open(&database).expect("initialize store");
    store
        .bind_root(root.to_str().expect("UTF-8 root"))
        .expect("bind root");
    store.publish_generation(None, []).expect("publish index");
    drop(store);
    let fixture = fixture_connection(&database);
    fixture
        .execute_batch("DROP TABLE import_name")
        .expect("remove import_name table");
    drop(fixture);

    assert_eq!(
        Store::doctor(&database, &root).status,
        HealthStatus::Unhealthy
    );
    assert!(matches!(
        Store::gc(&database, &root, GcOptions::default()),
        Err(StoreError::NotInitialized)
    ));
    assert!(matches!(
        Store::open_existing(&database),
        Err(StoreError::NotInitialized)
    ));
}

#[test]
fn operations_do_not_upgrade_an_old_schema() {
    use rhumbly_store::{HealthStatus, StoreError};

    let directory = tempdir().expect("create workspace");
    let root = directory.path().canonicalize().expect("canonical root");
    let database = root.join("index.sqlite");
    let mut store = Store::open(&database).expect("initialize store");
    store
        .bind_root(root.to_str().expect("UTF-8 root"))
        .expect("bind root");
    drop(store);
    fixture_connection(&database)
        .pragma_update(None, "user_version", 7)
        .expect("set an older schema marker");

    let report = Store::doctor(&database, &root);
    assert_eq!(report.status, HealthStatus::Degraded);
    assert_eq!(report.schema_version, Some(7));
    assert!(matches!(
        Store::gc(&database, &root, GcOptions::default()),
        Err(StoreError::NeedsReindex(7))
    ));
    assert_eq!(Store::doctor(&database, &root).schema_version, Some(7));
}
