use crate::{
    GenerationId, Store, StoreError,
    doctor::{file_sizes, generation_summary},
    extraction::collect_garbage,
    maintenance::checkpoint_warning,
    open::{SCHEMA_VERSION, has_index_schema, open_maintenance_writer, schema_version},
    read::ROOT_QUERY,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::{num::NonZeroU32, path::Path};

/// Generation retention and SQLite maintenance settings.
#[derive(Clone, Copy, Debug)]
pub struct GcOptions {
    /// Retention limit, reserving one slot for the active generation.
    pub keep_generations: NonZeroU32,
    /// Count eligible generations and file rows without writing.
    pub dry_run: bool,
    /// Checkpoint and compact after pruning.
    pub vacuum: bool,
}

impl Default for GcOptions {
    fn default() -> Self {
        Self {
            keep_generations: crate::RETAINED_GENERATIONS,
            dry_run: false,
            vacuum: false,
        }
    }
}

/// Result of planning or committing index garbage collection.
#[derive(Debug, Serialize)]
pub struct GcReport {
    /// Whether this report is a preview.
    pub dry_run: bool,
    /// Active generation protected by this operation.
    pub active_generation: Option<GenerationId>,
    /// Retention limit used by the operation.
    pub keep_generations: NonZeroU32,
    /// Generation rows removed or eligible for removal.
    pub generations: u64,
    /// File rows removed by cascade or eligible for removal.
    pub file_rows: u64,
    /// Whether SQLite completed VACUUM.
    pub vacuum_ran: bool,
    /// Post-commit maintenance errors.
    pub warnings: Vec<String>,
}

const CANDIDATES: &str = "WITH candidates AS MATERIALIZED (
    SELECT id FROM generation
    WHERE NOT EXISTS (SELECT 1 FROM published WHERE generation_id = generation.id)
    ORDER BY id DESC LIMIT -1 OFFSET ?1
)";

impl Store {
    /// Prunes an existing WAL index belonging to the given canonical root.
    /// Publication and pruning serialize through SQLite's immediate write transaction.
    pub fn gc(path: &Path, root: &Path, options: GcOptions) -> Result<GcReport, StoreError> {
        let sizes = file_sizes(path)?;
        if sizes.database.is_none() {
            return Err(StoreError::NotInitialized);
        }
        if sizes.wal.is_none() || sizes.shm.is_none() {
            return Err(StoreError::MissingWalSidecars);
        }
        let mut reader = Self::open_existing(path)?;
        if options.dry_run {
            return prune(&mut reader.connection, root, options);
        }
        // Reject foreign indexes before opening a writer. Prune checks ownership
        // again inside the transaction that selects and deletes generations.
        validate(&reader.connection, root)?;
        drop(reader);

        let mut writer = open_maintenance_writer(path)?;
        let mut report = prune(&mut writer, root, options)?;
        if options.vacuum {
            vacuum(&writer, &mut report);
        }
        Ok(report)
    }
}

fn prune(
    connection: &mut Connection,
    root: &Path,
    options: GcOptions,
) -> Result<GcReport, StoreError> {
    let tx = connection.transaction_with_behavior(if options.dry_run {
        TransactionBehavior::Deferred
    } else {
        TransactionBehavior::Immediate
    })?;
    validate(&tx, root)?;
    let summary = generation_summary(&tx)?;
    let keep_inactive = options.keep_generations.get() - 1;
    let file_rows: i64 = tx.query_row(
        &format!("{CANDIDATES} SELECT count(*) FROM file WHERE generation_id IN (SELECT id FROM candidates)"),
        [keep_inactive],
        |row| row.get(0),
    )?;
    let generations = if options.dry_run {
        summary.inactive.saturating_sub(u64::from(keep_inactive))
    } else {
        let deleted = tx.execute(
            &format!("{CANDIDATES} DELETE FROM generation WHERE id IN (SELECT id FROM candidates)"),
            [keep_inactive],
        )?;
        collect_garbage(&tx, None)?;
        u64::try_from(deleted)?
    };
    tx.commit()?;
    Ok(GcReport {
        dry_run: options.dry_run,
        active_generation: summary.active,
        keep_generations: options.keep_generations,
        generations,
        file_rows: u64::try_from(file_rows)?,
        vacuum_ran: false,
        warnings: Vec::new(),
    })
}

fn validate(connection: &Connection, root: &Path) -> Result<(), StoreError> {
    match schema_version(connection)? {
        0 => return Err(StoreError::NotInitialized),
        SCHEMA_VERSION if has_index_schema(connection)? => {}
        SCHEMA_VERSION => return Err(StoreError::NotInitialized),
        version => return Err(StoreError::NeedsReindex(version)),
    }
    let journal: String = connection.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    if journal != "wal" {
        return Err(StoreError::WalUnavailable(journal));
    }
    let stored: Option<String> = connection
        .query_row(ROOT_QUERY, [], |row| row.get(0))
        .optional()?;
    if stored.is_none() || stored.as_deref() != root.to_str() {
        return Err(StoreError::RootMismatch);
    }
    Ok(())
}

fn vacuum(connection: &Connection, report: &mut GcReport) {
    if let Some(warning) = checkpoint_warning(connection) {
        report.warnings.push(warning);
        return;
    }
    if let Err(error) = connection.execute_batch("VACUUM") {
        report
            .warnings
            .push(format!("SQLite vacuum failed: {error}"));
        return;
    }
    report.vacuum_ran = true;
    if let Some(warning) = checkpoint_warning(connection) {
        report.warnings.push(warning);
    }
}
