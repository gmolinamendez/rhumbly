use crate::{
    GenerationId, Store, StoreError,
    deadline::Watchdog,
    open::{
        SCHEMA_VERSION, canonical_db_path, connect, has_index_schema, read_only_uri, schema_version,
    },
    read::ROOT_QUERY,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{fs, io, path::Path, time::Duration};

mod report;

pub use report::{
    Check, CheckStatus, DoctorReport, FileSizes, GenerationSummary, HealthStatus, PageStats,
};

impl Store {
    /// Inspects the index for a canonical workspace root without initializing or upgrading it.
    pub fn doctor(path: &Path, root: &Path) -> DoctorReport {
        let mut report = DoctorReport {
            expected_schema_version: SCHEMA_VERSION,
            ..DoctorReport::default()
        };
        let valid_root = root.is_dir() && root.canonicalize().is_ok_and(|actual| actual == root);
        report.check(
            "repository_root",
            if valid_root {
                CheckStatus::Ok
            } else {
                CheckStatus::Fail
            },
            if valid_root {
                "workspace root is a canonical directory"
            } else {
                "invalid workspace root"
            },
            None,
        );
        if let Err(error) = inspect(path, root, &mut report) {
            report.check(
                "database_readability",
                CheckStatus::Fail,
                error.to_string(),
                None,
            );
        }
        report
    }
}

fn inspect(path: &Path, root: &Path, report: &mut DoctorReport) -> Result<(), StoreError> {
    let sizes = match file_sizes(path) {
        Ok(sizes) => sizes,
        Err(error) => {
            report.check("file_sizes", CheckStatus::Fail, error.to_string(), None);
            return Ok(());
        }
    };
    let exists = sizes.database.is_some();
    let has_sidecars = sizes.wal.is_some() && sizes.shm.is_some();
    let has_wal = sizes.wal.is_some();
    report.sizes = Some(sizes);
    report.check(
        "file_sizes",
        CheckStatus::Ok,
        "database and sidecar sizes inspected",
        None,
    );
    if !exists {
        report.check(
            "database_exists",
            CheckStatus::Warn,
            "index database is missing",
            Some("run `rhumbly index`"),
        );
        return Ok(());
    }
    report.check(
        "database_exists",
        CheckStatus::Ok,
        "index database exists",
        None,
    );
    if !has_sidecars && has_wal {
        return Err(StoreError::MissingWalSidecars);
    }
    let path = canonical_db_path(path)?;
    let uri = read_only_uri(&path, has_sidecars);
    let mut connection = connect(
        Path::new(&uri),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        std::time::Duration::from_secs(5),
    )?;
    let tx = connection.transaction()?;
    tx.query_row("SELECT count(*) FROM main.sqlite_schema", [], |_| Ok(()))?;
    report.check(
        "database_readability",
        CheckStatus::Ok,
        "SQLite database is readable",
        None,
    );
    inspect_integrity(&tx, report);
    inspect_journal(&tx, has_sidecars, report);
    inspect_pages(&tx, report);
    if inspect_schema(&tx, report) {
        inspect_binding(&tx, root, report);
        inspect_generations(&tx, report);
    }
    Ok(())
}

fn inspect_integrity(connection: &Connection, report: &mut DoctorReport) {
    let integrity = (|| -> Result<String, StoreError> {
        let _watchdog = Watchdog::start(connection, Duration::from_secs(2))?;
        Ok(connection.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?)
    })();
    match integrity {
        Ok(message) if message == "ok" => report.check("integrity", CheckStatus::Ok, message, None),
        Ok(message) => report.check(
            "integrity",
            CheckStatus::Fail,
            message,
            Some("rebuild the index"),
        ),
        Err(StoreError::Interrupted) => report.check(
            "integrity",
            CheckStatus::Warn,
            "integrity check exceeded its time budget",
            None,
        ),
        Err(error) => report.check("integrity", CheckStatus::Fail, error.to_string(), None),
    }
}

fn inspect_journal(connection: &Connection, has_sidecars: bool, report: &mut DoctorReport) {
    match connection.pragma_query_value(None, "journal_mode", |row| row.get::<_, String>(0)) {
        Ok(mode) => {
            let status = if mode == "wal" && has_sidecars {
                CheckStatus::Ok
            } else {
                CheckStatus::Warn
            };
            report.check(
                "journal_mode",
                status,
                format!("SQLite reports {mode}; WAL sidecars present: {has_sidecars}"),
                (status == CheckStatus::Warn).then_some("run `rhumbly index`"),
            );
            report.journal_mode = Some(mode);
        }
        Err(error) => report.check("journal_mode", CheckStatus::Fail, error.to_string(), None),
    }
}

fn inspect_pages(connection: &Connection, report: &mut DoctorReport) {
    match connection.query_row(
        "SELECT (SELECT freelist_count FROM pragma_freelist_count),
                (SELECT page_count FROM pragma_page_count),
                (SELECT page_size FROM pragma_page_size)",
        [],
        |row| {
            Ok(PageStats {
                freelist_count: row.get(0)?,
                page_count: row.get(1)?,
                page_size: row.get(2)?,
            })
        },
    ) {
        Ok(pages) => {
            report.check(
                "pages",
                CheckStatus::Ok,
                format!(
                    "{} free of {} pages ({} bytes per page)",
                    pages.freelist_count, pages.page_count, pages.page_size
                ),
                None,
            );
            report.pages = Some(pages);
        }
        Err(error) => report.check("pages", CheckStatus::Fail, error.to_string(), None),
    }
}

fn inspect_schema(connection: &Connection, report: &mut DoctorReport) -> bool {
    report.schema_version = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .ok();
    let version = schema_version(connection).and_then(|version| {
        if version == SCHEMA_VERSION && !has_index_schema(connection)? {
            return Err(StoreError::NotInitialized);
        }
        Ok(version)
    });
    match version {
        Ok(SCHEMA_VERSION) => report.check(
            "schema_version",
            CheckStatus::Ok,
            format!("schema version {SCHEMA_VERSION}"),
            None,
        ),
        Ok(version) => {
            report.check(
                "schema_version",
                CheckStatus::Warn,
                format!("schema version {version}, expected {SCHEMA_VERSION}"),
                Some("run `rhumbly index`"),
            );
            return false;
        }
        Err(error) => {
            report.check("schema_version", CheckStatus::Fail, error.to_string(), None);
            return false;
        }
    }
    true
}

fn inspect_binding(connection: &Connection, root: &Path, report: &mut DoctorReport) {
    match connection
        .query_row(ROOT_QUERY, [], |row| row.get::<_, String>(0))
        .optional()
    {
        Ok(Some(stored)) if Some(stored.as_str()) == root.to_str() => report.check(
            "root_binding",
            CheckStatus::Ok,
            "index belongs to this workspace",
            None,
        ),
        Ok(None) => report.check(
            "root_binding",
            CheckStatus::Warn,
            "index has no workspace binding",
            Some("run `rhumbly index`"),
        ),
        Ok(Some(_)) => report.check(
            "root_binding",
            CheckStatus::Fail,
            "index belongs to a different workspace",
            Some("restore the index to its original workspace or rebuild it here"),
        ),
        Err(error) => report.check("root_binding", CheckStatus::Fail, error.to_string(), None),
    }
}

fn inspect_generations(connection: &Connection, report: &mut DoctorReport) {
    match generation_summary(connection) {
        Ok(summary) => {
            let (status, message, hint) = match summary.active {
                None => (
                    CheckStatus::Warn,
                    format!("no published generation; {} inactive", summary.inactive),
                    Some("run `rhumbly index`"),
                ),
                Some(active) if summary.inactive > 0 => (
                    CheckStatus::Warn,
                    format!(
                        "generation {active} published; {} inactive",
                        summary.inactive
                    ),
                    Some("run `rhumbly gc --dry-run`"),
                ),
                Some(active) => (
                    CheckStatus::Ok,
                    format!("generation {active} published; 0 inactive"),
                    None,
                ),
            };
            report.check("generations", status, message, hint);
            report.generations = Some(summary);
        }
        Err(error) => report.check("generations", CheckStatus::Fail, error.to_string(), None),
    }
}

pub(super) fn generation_summary(connection: &Connection) -> Result<GenerationSummary, StoreError> {
    let (active, published, total): (Option<GenerationId>, bool, i64) = connection.query_row(
        "SELECT (SELECT g.id FROM published p JOIN generation g ON g.id = p.generation_id),
                EXISTS (SELECT 1 FROM published),
                (SELECT count(*) FROM generation)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if published && active.is_none() {
        return Err(StoreError::MissingGeneration);
    }
    Ok(GenerationSummary {
        active,
        inactive: u64::try_from(total)? - u64::from(active.is_some()),
    })
}

pub(super) fn file_sizes(path: &Path) -> Result<FileSizes, StoreError> {
    let sidecar = |suffix| {
        let mut filename = path.as_os_str().to_owned();
        filename.push(suffix);
        file_size(Path::new(&filename))
    };
    Ok(FileSizes {
        database: file_size(path)?,
        wal: sidecar("-wal")?,
        shm: sidecar("-shm")?,
    })
}

fn file_size(path: &Path) -> Result<Option<u64>, StoreError> {
    let source = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => return Ok(Some(metadata.len())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Ok(_) => io::Error::new(io::ErrorKind::InvalidInput, "expected a regular file"),
        Err(error) => error,
    };
    Err(StoreError::IndexFile {
        path: path.to_owned(),
        source,
    })
}
