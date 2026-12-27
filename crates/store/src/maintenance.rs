use crate::open::BUSY_TIMEOUT;
use rusqlite::Connection;
use std::time::Duration;

/// Warnings from best-effort maintenance after publication commits.
#[derive(Debug, Default)]
pub struct MaintenanceReport {
    /// Messages that a caller can surface as diagnostics.
    pub warnings: Vec<String>,
}

pub(super) fn maintain(connection: &Connection) -> MaintenanceReport {
    let mut report = MaintenanceReport::default();
    // A concurrent reader can keep WAL pages pinned. Publication already committed.
    if let Err(error) = connection.busy_timeout(Duration::ZERO) {
        report
            .warnings
            .push(format!("could not set SQLite maintenance timeout: {error}"));
        return report;
    }
    for (pragma, operation) in [
        ("PRAGMA optimize;", "optimize"),
        ("PRAGMA incremental_vacuum(64);", "incremental vacuum"),
    ] {
        if let Err(error) = run_pragma(connection, pragma) {
            report
                .warnings
                .push(format!("SQLite {operation} failed: {error}"));
        }
    }
    if let Some(warning) = checkpoint_warning(connection) {
        report.warnings.push(warning);
    }
    if let Err(error) = connection.busy_timeout(BUSY_TIMEOUT) {
        report
            .warnings
            .push(format!("could not restore SQLite busy timeout: {error}"));
    }
    report
}

fn run_pragma(connection: &Connection, pragma: &str) -> rusqlite::Result<()> {
    // Incremental vacuum emits one row for each reclaimed page.
    let mut statement = connection.prepare(pragma)?;
    let mut rows = statement.query([])?;
    while rows.next()?.is_some() {}
    Ok(())
}

pub(super) fn checkpoint_warning(connection: &Connection) -> Option<String> {
    match connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, bool>(0)
    }) {
        Ok(false) => None,
        Ok(true) => Some("index WAL checkpoint is busy".to_owned()),
        Err(error) => Some(format!("index WAL checkpoint failed: {error}")),
    }
}
