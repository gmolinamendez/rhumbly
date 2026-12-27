use crate::{Store, StoreError};
use rusqlite::{Connection, FileControl, OpenFlags, TransactionBehavior, config::DbConfig};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const BOOTSTRAP_SQL: &str = "PRAGMA auto_vacuum = INCREMENTAL;";
const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../migrations/0001_init.sql")),
    (2, include_str!("../migrations/0002_structural_symbols.sql")),
    (3, include_str!("../migrations/0003_call_sites.sql")),
    (4, include_str!("../migrations/0004_receiver_type.sql")),
    (5, include_str!("../migrations/0005_type_hierarchy.sql")),
    (6, include_str!("../migrations/0006_value_types.sql")),
    (7, include_str!("../migrations/0007_arity.sql")),
    (8, include_str!("../migrations/0008_type_arity.sql")),
    (9, include_str!("../migrations/0009_semantic_edges.sql")),
    (10, include_str!("../migrations/0010_import_facts.sql")),
    (11, include_str!("../migrations/0011_observations.sql")),
    (12, include_str!("../migrations/0012_receiver_class.sql")),
    (13, include_str!("../migrations/0013_plain_scope.sql")),
    (14, include_str!("../migrations/0014_import_names.sql")),
];
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const SCHEMA_VERSION: u32 = MIGRATIONS[MIGRATIONS.len() - 1].0;
pub(crate) const APPLICATION_ID: i64 = 0x4154_4C53;

impl Store {
    /// Opens or creates a database and applies pending migrations.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let mut connection = connect(
            &canonical_db_path(path)?,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
            BUSY_TIMEOUT,
        )?;
        // Inspect database ownership before changing its persistent journal mode.
        let version = schema_version(&connection)?;
        if version == 0 {
            // Entering WAL can initialize page one with the current vacuum layout.
            connection.execute_batch(BOOTSTRAP_SQL)?;
            require_incremental_vacuum(&connection)?;
        }
        let journal: String =
            connection.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        if journal != "wal" {
            return Err(StoreError::WalUnavailable(journal));
        }
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "journal_size_limit", 67_108_864)?;
        // Readers need existing sidecars to access WAL without creating them.
        connection.file_control(Some("main"), FileControl::PersistWal(&mut 1))?;
        if version < SCHEMA_VERSION {
            migrate(&mut connection)?;
        }
        Ok(Self { connection })
    }
    /// Opens an existing, initialized database with SQLite read-only access.
    ///
    /// Close this handle before opening a writer in the same process. SQLite
    /// can share the read-only WAL mapping between handles to the same file.
    pub fn open_existing(path: &Path) -> Result<Self, StoreError> {
        Self::open_existing_with_busy_timeout(path, BUSY_TIMEOUT)
    }

    /// Opens the read-only store with a bounded wait for SQLite lock contention.
    pub fn open_existing_with_busy_timeout(
        path: &Path,
        busy_timeout: Duration,
    ) -> Result<Self, StoreError> {
        let path = canonical_db_path(path)?;
        let has_sidecars = has_wal_sidecars(&path);
        // With missing sidecars, inspect the main file only to classify the error.
        // A published snapshot always comes from a normal, WAL-aware connection.
        let uri = read_only_uri(&path, has_sidecars);
        let connection = connect(
            Path::new(&uri),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
            busy_timeout,
        )?;
        let version = schema_version(&connection)?;
        if version == 0 {
            return Err(StoreError::NotInitialized);
        }
        if version < SCHEMA_VERSION {
            return Err(StoreError::NeedsReindex(version));
        }
        if !has_index_schema(&connection)? {
            return Err(StoreError::NotInitialized);
        }
        if !has_sidecars {
            return Err(StoreError::MissingWalSidecars);
        }
        Ok(Self { connection })
    }
}

// Maintenance must not create or migrate an index or switch its journal mode.
pub(super) fn open_maintenance_writer(path: &Path) -> Result<Connection, StoreError> {
    let connection = connect(
        &canonical_db_path(path)?,
        OpenFlags::SQLITE_OPEN_READ_WRITE,
        BUSY_TIMEOUT,
    )?;
    connection.file_control(Some("main"), FileControl::PersistWal(&mut 1))?;
    Ok(connection)
}

pub(super) fn canonical_db_path(path: &Path) -> Result<PathBuf, StoreError> {
    let filename = path
        .file_name()
        .ok_or_else(|| StoreError::InvalidPath(path.to_owned()))?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // Resolve directory aliases (such as /var on macOS) while retaining
    // SQLite's no-follow protection for the database file.
    let directory = parent
        .canonicalize()
        .map_err(|source| StoreError::Directory {
            path: parent.to_owned(),
            source,
        })?;
    Ok(directory.join(filename))
}

pub(super) fn connect(
    path: &Path,
    flags: OpenFlags,
    busy_timeout: Duration,
) -> Result<Connection, StoreError> {
    let connection = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    connection.busy_timeout(busy_timeout.min(BUSY_TIMEOUT))?;
    connection.pragma_update(None, "foreign_keys", true)?;
    connection.pragma_update(None, "trusted_schema", false)?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    Ok(connection)
}

fn has_wal_sidecars(path: &Path) -> bool {
    ["-wal", "-shm"].iter().all(|suffix| {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        fs::symlink_metadata(sidecar).is_ok_and(|metadata| metadata.is_file())
    })
}

pub(super) fn read_only_uri(path: &Path, has_sidecars: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut uri = String::from("file:");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"/:._-~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            uri.push('%');
            uri.push(char::from(HEX[usize::from(byte >> 4)]));
            uri.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    uri.push_str(if has_sidecars {
        "?readonly_shm=1"
    } else {
        "?immutable=1"
    });
    uri
}

pub(crate) fn schema_version(connection: &Connection) -> Result<u32, StoreError> {
    let (application_id, version, has_schema): (i64, i64, bool) = connection.query_row(
        "SELECT (SELECT application_id FROM pragma_application_id),
                (SELECT user_version FROM pragma_user_version),
                EXISTS (SELECT 1 FROM sqlite_schema)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    match (application_id, version, has_schema) {
        (0, 0, false) => Ok(0),
        (APPLICATION_ID, 0, _) | (APPLICATION_ID, _, false) => Err(StoreError::NotInitialized),
        (APPLICATION_ID, version, true) if version > 0 => {
            if version > i64::from(SCHEMA_VERSION) {
                return Err(StoreError::SchemaTooNew(version));
            }
            Ok(u32::try_from(version)?)
        }
        _ => Err(StoreError::NotRhumblyDatabase),
    }
}

pub(super) fn has_index_schema(connection: &Connection) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT count(*) = 16 FROM main.sqlite_schema
         WHERE type = 'table' AND name IN (
             'generation', 'file', 'published', 'meta', 'content', 'extraction',
             'symbol', 'reference', 'symbol_base',
             'semantic_index', 'semantic_symbol_name', 'semantic_symbol', 'semantic_edge',
             'import_fact', 'observation', 'import_name'
         )",
        [],
        |row| row.get(0),
    )
}

fn require_incremental_vacuum(connection: &Connection) -> Result<(), StoreError> {
    let mode: i64 = connection.pragma_query_value(None, "auto_vacuum", |row| row.get(0))?;
    if mode != 2 {
        return Err(StoreError::AutoVacuumUnavailable);
    }
    Ok(())
}

fn migrate(connection: &mut Connection) -> Result<(), StoreError> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = schema_version(&tx)?;
    if current == 0 {
        require_incremental_vacuum(&tx)?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
    }
    for &(version, sql) in MIGRATIONS {
        if version > current {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", version)?;
        }
    }
    tx.commit()?;
    Ok(())
}
