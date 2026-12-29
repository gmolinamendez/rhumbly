use super::{
    open::{APPLICATION_ID, SCHEMA_VERSION, schema_version},
    *,
};
use rhumbly_core::CoreError;
use rusqlite::ErrorCode;
use std::time::Duration;
use tempfile::tempdir;

mod structural;

fn record(path: &str, size: u64) -> FileRecord {
    FileRecord {
        path: RelativePath::new(path).expect("valid fixture path"),
        size,
        mtime_ns: 10,
        content_hash: Some(ContentHash::new([7; 32])),
        file_state: FileState::Hashed,
    }
}

#[test]
fn migration_configures_sqlite_and_reopens_idempotently() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    for _ in 0..2 {
        let mut store = Store::open(&path)?;
        let conn = &store.connection;
        assert_eq!(schema_version(conn)?, SCHEMA_VERSION);
        let journal: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        let foreign_keys: bool = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
        let timeout: i64 = conn.pragma_query_value(None, "busy_timeout", |row| row.get(0))?;
        let synchronous: i64 = conn.pragma_query_value(None, "synchronous", |row| row.get(0))?;
        assert_eq!(
            (journal.as_str(), foreign_keys, timeout, synchronous),
            ("wal", true, 5000, 1)
        );
        let auto_vacuum: i64 = conn.pragma_query_value(None, "auto_vacuum", |row| row.get(0))?;
        let application_id: i64 =
            conn.pragma_query_value(None, "application_id", |row| row.get(0))?;
        assert_eq!((auto_vacuum, application_id), (2, APPLICATION_ID));
        assert!(store.published_snapshot()?.is_none());
    }
    Ok(())
}

#[test]
fn rejects_newer_schema() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    let future_version = i64::from(SCHEMA_VERSION) + 1;
    {
        let store = Store::open(&path)?;
        store
            .connection
            .pragma_update(None, "user_version", future_version)?;
    }
    assert!(matches!(
        Store::open(&path),
        Err(StoreError::SchemaTooNew(version)) if version == future_version
    ));
    Ok(())
}

#[test]
fn publish_replaces_generation_and_returns_sorted_files() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let previous = store.publish_generation(None, [record("previous", 1)])?;
    let revision = Revision::new("1234567890abcdef1234567890abcdef12345678")?;
    let current =
        store.publish_generation(Some(&revision), [record("z.txt", 2), record("a.txt", 3)])?;
    let (published, files) = store.published_snapshot()?.expect("published generation");
    assert!(previous < current);
    assert_eq!(
        (published.id, published.revision, published.file_count),
        (current, Some(revision), 2)
    );
    assert_eq!(files, [record("a.txt", 3), record("z.txt", 2)]);
    let generations: i64 =
        store
            .connection
            .query_row("SELECT count(*) FROM generation", [], |row| row.get(0))?;
    assert_eq!(generations, 2);
    Ok(())
}

#[test]
fn publication_retains_two_generations_then_collects_old_facts() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let file = |path: &str, byte: u8| FileRecord {
        path: RelativePath::new(path).expect("valid fixture path"),
        size: 1,
        mtime_ns: 0,
        content_hash: Some(ContentHash::new([byte; 32])),
        file_state: FileState::Hashed,
    };
    let first = store.publish_generation(None, [file("first.rs", 1)])?;
    let second = store.publish_generation(None, [file("second.rs", 2)])?;
    store.connection.execute(
        "INSERT INTO extraction (content_id, extractor, language, status)
         SELECT id, 'fixture', 'rust', 'ok' FROM content",
        [],
    )?;
    let third = store.publish_generation(None, [file("third.rs", 3)])?;

    assert_eq!(store.generation_ids()?, [second, third]);
    assert!(store.generation_pair_facts(first, third)?.is_none());
    let retained_counts: (i64, i64, i64) = store.connection.query_row(
        "SELECT (SELECT count(*) FROM file), (SELECT count(*) FROM content),
                        (SELECT count(*) FROM extraction)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(retained_counts, (2, 2, 1));
    Ok(())
}

#[test]
fn invalid_publish_preserves_last_generation() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let previous = store.publish_generation(None, [record("previous", 1)])?;
    assert!(
        store
            .publish_generation(None, [record("duplicate", 2), record("duplicate", 3)])
            .is_err()
    );
    assert!(matches!(
        store.publish_generation(None, [record("valid", 1), record("too-large", u64::MAX)]),
        Err(StoreError::Integer(_))
    ));
    let (generation, files) = store.published_snapshot()?.expect("prior publication");
    assert_eq!(generation.id, previous);
    assert_eq!(files, [record("previous", 1)]);
    let generations: i64 =
        store
            .connection
            .query_row("SELECT count(*) FROM generation", [], |row| row.get(0))?;
    assert_eq!(generations, 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn store_refuses_symlink_at_database_filename() -> Result<(), StoreError> {
    use std::os::unix::fs::symlink;

    let directory = tempdir().expect("create database directory");
    let target = directory.path().join("target.sqlite");
    drop(Store::open(&target)?);
    let link = directory.path().join("index.sqlite");
    symlink(target, &link).expect("create database symlink");
    assert!(Store::open(&link).is_err());
    Ok(())
}

#[test]
fn hashed_file_requires_a_digest() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let mut store = Store::open(&directory.path().join("index.sqlite"))?;
    let invalid = FileRecord {
        content_hash: None,
        ..record("source.rs", 3)
    };
    assert!(matches!(
        store.publish_generation(None, [invalid]),
        Err(StoreError::Sqlite(error))
            if error.sqlite_error_code() == Some(ErrorCode::ConstraintViolation)
    ));
    assert!(store.published_snapshot()?.is_none());
    Ok(())
}

#[test]
fn refuses_foreign_sqlite_database_before_enabling_wal() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("other.sqlite");
    let foreign = Connection::open(&path)?;
    foreign.execute_batch("CREATE TABLE records (id INTEGER PRIMARY KEY);")?;

    assert!(matches!(
        Store::open(&path),
        Err(StoreError::NotRhumblyDatabase)
    ));
    let journal: String = foreign.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    assert_eq!(journal, "delete");
    Ok(())
}

#[test]
fn maps_a_conflicting_sqlite_writer_to_busy() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    let mut store = Store::open(&path)?;
    store.connection.busy_timeout(Duration::ZERO)?;
    let mut other = Connection::open(&path)?;
    let _transaction = other.transaction_with_behavior(TransactionBehavior::Immediate)?;

    assert!(matches!(
        store.publish_generation(None, [record("source.rs", 3)]),
        Err(StoreError::Busy(_))
    ));
    Ok(())
}

#[test]
fn every_open_applies_sqlite_hardening() -> Result<(), StoreError> {
    use rusqlite::config::DbConfig;

    let directory = tempdir().expect("create database directory");
    // Windows file names cannot contain `?`.
    let name = if cfg!(windows) {
        "index #%.sqlite"
    } else {
        "index ?#%.sqlite"
    };
    let path = directory.path().join(name);
    let store = Store::open(&path)?;
    let reader = Store::open_existing(&path)?;
    assert!(!store.connection.is_readonly("main")?);
    assert!(reader.connection.is_readonly("main")?);

    for connection in [&store.connection, &reader.connection] {
        let trusted: bool =
            connection.pragma_query_value(None, "trusted_schema", |row| row.get(0))?;
        assert!(!trusted);
        assert!(connection.db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE)?);
    }
    Ok(())
}

#[test]
fn read_only_snapshot_does_not_create_or_change_wal_files() -> Result<(), StoreError> {
    use std::fs;

    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    let wal = path.with_file_name("index.sqlite-wal");
    let shm = path.with_file_name("index.sqlite-shm");
    let mut store = Store::open(&path)?;
    let published = store.publish_generation(None, [record("source.rs", 3)])?;
    drop(store);
    let before = [&path, &wal, &shm].map(|path| fs::read(path).expect("read database files"));

    let mut reader = Store::open_existing(&path)?;
    let (generation, files) = reader.published_snapshot()?.expect("published generation");
    assert_eq!(generation.id, published);
    assert_eq!(files, [record("source.rs", 3)]);
    drop(reader);
    assert_eq!(
        before,
        [&path, &wal, &shm].map(|path| fs::read(path).expect("read database files"))
    );

    fs::remove_file(shm).expect("remove transient sidecar from fixture");
    assert!(matches!(
        Store::open_existing(&path),
        Err(StoreError::MissingWalSidecars)
    ));
    assert!(!path.with_file_name("index.sqlite-shm").exists());
    Ok(())
}

#[test]
fn read_only_open_rejects_missing_rhumbly_schema() -> Result<(), StoreError> {
    let directory = tempdir().expect("create database directory");
    let path = directory.path().join("index.sqlite");
    let store = Store::open(&path)?;
    store.connection.execute_batch("DROP TABLE meta")?;
    assert!(matches!(
        Store::open_existing(&path),
        Err(StoreError::NotInitialized)
    ));
    Ok(())
}
