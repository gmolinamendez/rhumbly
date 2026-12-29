use crate::{GenerationId, open::SCHEMA_VERSION};
use rhumbly_core::CoreError;
use rusqlite::ErrorCode;
use std::{io, num::TryFromIntError, path::PathBuf, time::SystemTimeError};
use thiserror::Error;

/// An index could not be opened, read, or updated.
#[derive(Debug, Error)]
pub enum StoreError {
    /// The database path does not name a file.
    #[error("expected a database filename at {:?}", rhumbly_core::simplified(.0))]
    InvalidPath(PathBuf),
    /// The database's parent directory is not accessible.
    #[error(
        "could not resolve database directory {:?}",
        rhumbly_core::simplified(path)
    )]
    Directory {
        /// Directory supplied by the caller.
        path: PathBuf,
        /// Filesystem error details.
        #[source]
        source: io::Error,
    },
    /// An index database or sidecar is inaccessible or is not a regular file.
    #[error("could not inspect index file {:?}", rhumbly_core::simplified(path))]
    IndexFile {
        /// Database or sidecar path.
        path: PathBuf,
        /// Filesystem error details.
        #[source]
        source: io::Error,
    },
    /// The database is unbound or belongs to a different workspace.
    #[error("index is not bound to the requested workspace root")]
    RootMismatch,
    /// The published pointer refers to a missing generation.
    #[error("published generation is missing")]
    MissingGeneration,
    /// SQLite rejected an operation.
    #[error("SQLite operation failed")]
    Sqlite(#[source] rusqlite::Error),
    /// Another SQLite connection holds a conflicting lock.
    #[error("index database is busy")]
    Busy(#[source] rusqlite::Error),
    /// The existing database does not carry Rhumbly's application identity.
    #[error("database is not an Rhumbly index")]
    NotRhumblyDatabase,
    /// The file does not contain an initialized Rhumbly index.
    #[error("index database is not initialized")]
    NotInitialized,
    /// The persisted schema is older than this reader supports.
    #[error("index schema version {0} is obsolete. Run `rhumbly index`")]
    NeedsReindex(u32),
    /// A read-only connection requires existing WAL sidecars.
    #[error("index WAL files are missing or inaccessible. Run `rhumbly index`")]
    MissingWalSidecars,
    /// This binary cannot read the schema version.
    #[error("index schema version {0} is newer than supported version {SCHEMA_VERSION}")]
    SchemaTooNew(i64),
    /// SQLite could not use WAL mode for the index.
    #[error("index requires WAL journal mode, but SQLite returned {0}")]
    WalUnavailable(String),
    /// SQLite could not enable incremental auto-vacuum before migration.
    #[error("index requires incremental auto-vacuum before migration")]
    AutoVacuumUnavailable,
    /// An on-disk file state is outside the data contract.
    #[error("invalid file state in index store")]
    InvalidFileState,
    /// A decoded value violates the data contract.
    #[error("invalid value in index store")]
    InvalidValue(#[from] CoreError),
    /// An integer does not fit its storage or domain representation.
    #[error("integer out of range for index store")]
    Integer(#[from] TryFromIntError),
    /// The system clock precedes the Unix epoch.
    #[error("invalid generation creation time")]
    Clock(#[from] SystemTimeError),
    /// A cache row used during indexing was retired before publication.
    #[error("extraction cache changed during indexing; run `rhumbly index` again")]
    ExtractionCacheChanged,
    /// The number of inserted symbols differs from the extraction.
    #[error("incorrect symbol count for extraction {0}")]
    SymbolCount(i64),
    /// The base rows written do not match the validated type symbols.
    #[error("incorrect symbol bases for extraction {0}")]
    SymbolBases(i64),
    /// The number of inserted references differs from the extraction.
    #[error("incorrect reference count for extraction {0}")]
    ReferenceCount(i64),
    /// A persisted call site names an invalid language or enclosing symbol.
    #[error("invalid call site in index store")]
    InvalidCallSite,
    /// A persisted extraction status is neither `ok` nor `partial`.
    #[error("invalid extraction status in index store")]
    InvalidExtractionStatus,
    /// A persisted semantic edge kind is outside the schema contract.
    #[error("invalid semantic edge kind in index store")]
    InvalidSemanticEdgeKind,
    /// A caller-supplied semantic index payload violated a storage invariant.
    #[error("invalid semantic index input: {0}")]
    InvalidSemanticInput(&'static str),
    /// The query deadline interrupted a running statement.
    #[error("query interrupted at its deadline")]
    Interrupted,
    /// Adding observations would exceed the per-snapshot storage bound.
    #[error("snapshot observation limit of 200000 rows exceeded")]
    ObservationLimit,
    /// A trace was mapped against a generation that is no longer active.
    #[error(
        "cannot record observations for inactive generation {requested}; published generation is {published:?}"
    )]
    InactiveObservationGeneration {
        /// Generation used while mapping the trace.
        requested: GenerationId,
        /// Generation active when the write transaction began.
        published: Option<GenerationId>,
    },
    /// A targeted generation lookup exceeded its source-definition bound.
    #[error("generation source-definition limit of 100000 rows exceeded")]
    GenerationFactLimit,
    /// The deadline watchdog thread could not start.
    #[error("could not start the query deadline watchdog")]
    Watchdog(#[source] io::Error),
    /// Stored file rows do not match the published generation's count.
    #[error("incorrect file count for generation {0}")]
    FileCount(GenerationId),
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy) => Self::Busy(error),
            Some(ErrorCode::OperationInterrupted) => Self::Interrupted,
            _ => Self::Sqlite(error),
        }
    }
}
