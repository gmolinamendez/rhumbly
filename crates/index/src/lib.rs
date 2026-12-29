//! One-shot initialization, indexing, and freshness checks.
#![forbid(unsafe_code)]

mod extraction;
mod hashing;
pub mod invalidation;
mod observed;
mod operations;
mod published;
mod purge;
mod reconcile;
mod scip_ingest;
pub mod semantic;
pub mod snapshot_import;
mod status;
mod watch;

pub use extraction::current_extractor_ids;
pub use invalidation::{
    BeforeAfterExtraction, ChangeScope, ChangedFile, ClassifiedChange, ExtractionSnapshot,
    FileChangeKind, InvalidationError, InvalidationGraph, InvalidationLimits, InvalidationMode,
    InvalidationPlan, InvalidationReason, SymbolSurface, build_graph_from_snapshot,
    classify_change, classify_changes, is_build_input, plan_from_store, plan_invalidation,
};
use observed::ObservedFiles;
pub use rhumbly_adapters::ExtractLimits;
use rhumbly_core::ExtractionCounts;
pub use rhumbly_store::{
    CheckStatus, DoctorReport, FileRecord, FileState, GcOptions, GcReport, GenerationId,
    HealthStatus, PublishedGeneration, PublishedSnapshot,
};
pub use rhumbly_workspace::{SkipCounts, WalkLimits, WorkspaceKind};

pub use operations::{doctor, gc};
pub use published::{
    PublishedState, open_published_store, read_bounded_published, read_bounded_published_calls,
    read_published, read_published_calls, read_published_export, read_published_graph,
    read_published_matching_files, read_published_symbols, read_with as read_workspace_store,
};
pub use purge::purge;
pub use reconcile::{ReconcileReason, Rename, WatchEvent, reconcile_once};
pub use scip_ingest::{ScipImportReport, import_scip};
pub use status::*;
pub use watch::{WatchOptions, watch};

use rhumbly_core::Revision;
use rhumbly_store::{Store, StoreError};
use rhumbly_workspace::{Workspace, WorkspaceError, discover, open_lock_file, walk};
use std::{
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use thiserror::Error;

const DATABASE_FILE: &str = "index.sqlite";
const LOCK_FILE: &str = "index.lock";

/// Workspace storage is ready to receive an index.
#[derive(Debug)]
pub struct InitReport {
    /// Canonical workspace root.
    pub workspace_root: PathBuf,
    /// The type of workspace.
    pub kind: WorkspaceKind,
    /// Path to the migrated SQLite index.
    pub index_db: PathBuf,
}

/// Summary of one successfully published generation.
#[derive(Debug)]
pub struct IndexReport {
    /// Published generation identifier.
    pub generation: GenerationId,
    /// Git revision at the start of indexing.
    pub revision: Option<Revision>,
    /// Files recorded, including oversized files.
    pub files_indexed: usize,
    /// Files recorded without a digest because of their size.
    pub oversized: usize,
    /// Entries skipped by the walker.
    pub skipped: SkipCounts,
    /// Files that could not be read for hashing.
    pub unreadable: usize,
    /// Files changed or removed between enumeration and hashing.
    pub changed_during_index: usize,
    /// Structural extraction counters.
    pub extraction: ExtractionCounts,
    /// Nonfatal issues encountered during SQLite maintenance.
    pub maintenance_warnings: Vec<String>,
    /// Wall time for discovery, hashing, and publication, in milliseconds.
    pub elapsed_ms: u128,
}

/// A workspace could not be initialized, indexed, or compared.
#[derive(Debug, Error)]
pub enum IndexError {
    /// The structural index changed between semantic execution and import.
    #[error("published generation changed during semantic indexing; retry indexing")]
    SemanticGenerationChanged,
    /// Generated SCIP had no importable source facts.
    #[error(
        "generated SCIP contains zero {0}; check indexer dependencies and project configuration"
    )]
    EmptyGeneratedScip(&'static str),
    /// Workspace discovery or enumeration failed.
    #[error("workspace operation failed")]
    Workspace(#[from] WorkspaceError),
    /// SCIP protobuf decoding failed.
    #[error("SCIP decode failed")]
    Scip(#[from] rhumbly_adapters::scip::ScipError),
    /// The index database operation failed.
    #[error("index store operation failed")]
    Store(#[from] StoreError),
    /// Filesystem access failed.
    #[error("could not access {:?}", rhumbly_core::simplified(path))]
    Io {
        /// Path involved in the failure.
        path: PathBuf,
        /// Filesystem error details.
        #[source]
        source: io::Error,
    },
    /// Another indexing process holds the workspace writer lock.
    #[error("another rhumbly index is running")]
    IndexLocked,
    /// The index belongs to another canonical workspace root.
    #[error(
        "index belongs to {:?}, but the discovered workspace root is {:?}. To recover, delete {} and run `rhumbly init`",
        rhumbly_core::simplified(Path::new(stored)),
        rhumbly_core::simplified(actual),
        rhumbly_core::simplified(index_dir).display()
    )]
    RootMismatch {
        /// The root previously recorded in the index.
        stored: String,
        /// The current canonical workspace root.
        actual: PathBuf,
        /// Index directory still bound to the old root.
        index_dir: PathBuf,
    },
    /// Hashing read more cumulative bytes than the configured limit. The limit is
    /// checked after each file, so a run may overshoot it by at most one file
    /// (at most `max_file_bytes`).
    #[error("indexing would read more than the {0} byte total limit")]
    TotalBytesExceeded(u64),
    /// SQLite root metadata requires a UTF-8 workspace path.
    #[error("workspace root is not valid UTF-8: {:?}", rhumbly_core::simplified(.0))]
    InvalidRoot(PathBuf),
    /// `rhumbly watch` was started before any generation was published.
    #[error("no published generation; run `rhumbly index`")]
    NotIndexed,
    /// Debounce or reconcile interval is outside the supported range.
    #[error("watch debounce must be at most 60s and reconcile must be from 1ms to 60s")]
    WatchInterval,
    /// The watcher channel closed.
    #[error("the filesystem watcher stopped")]
    WatchStopped,
    /// The filesystem watcher could not be started.
    #[error(
        "could not watch the workspace at {:?}",
        rhumbly_core::simplified(path)
    )]
    Watch {
        /// Workspace root that could not be watched.
        path: PathBuf,
        /// Watcher failure.
        #[source]
        source: notify::Error,
    },
    /// A file record the indexer just wrote was missing. This is a bug.
    #[error("internal indexer error")]
    Internal,
    /// The private index path has an unexpected type.
    #[error("expected a real {expected} at {:?}", rhumbly_core::simplified(path))]
    UnexpectedType {
        /// Path involved in the failure.
        path: PathBuf,
        /// Expected filesystem entry type.
        expected: &'static str,
    },
    /// A purge target is outside the expected Rhumbly-owned index location or is a symlink.
    #[error("refusing to purge unowned or symlinked index path {:?}", rhumbly_core::simplified(.0))]
    UnsafePurgePath(PathBuf),
}

impl IndexError {
    fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}

/// Creates the private index directory and migrates an empty or existing store.
pub fn init(start: &Path) -> Result<InitReport, IndexError> {
    let workspace = discover(start)?;
    let directory = create_index_dir(&workspace)?;
    let (index_db, _) = open_store(&workspace, &directory)?;
    Ok(InitReport {
        workspace_root: workspace.root,
        kind: workspace.kind,
        index_db,
    })
}

/// Bounds for walking, parsing one file, and extracting across a generation.
pub struct IndexLimits {
    /// Workspace walk and hashing limits.
    pub walk: WalkLimits,
    /// Per-file structural extraction limits.
    pub extraction: ExtractLimits,
    /// Wall time after which the run starts no more extractions.
    pub extraction_deadline: Duration,
}

impl Default for IndexLimits {
    fn default() -> Self {
        Self {
            walk: WalkLimits::default(),
            extraction: ExtractLimits::default(),
            extraction_deadline: Duration::from_secs(120),
        }
    }
}

/// Enumerates and hashes files with default structural extraction limits.
pub fn index(start: &Path, limits: &WalkLimits) -> Result<IndexReport, IndexError> {
    index_with_limits(
        start,
        &IndexLimits {
            walk: *limits,
            ..IndexLimits::default()
        },
    )
}

/// Publishes a generation using explicit walk and structural extraction limits.
pub fn index_with_limits(start: &Path, limits: &IndexLimits) -> Result<IndexReport, IndexError> {
    let started = Instant::now();
    let workspace = discover(start)?;
    let directory = create_index_dir(&workspace)?;
    let _lock = lock_index(&directory)?;
    let (_, mut store) = open_store(&workspace, &directory)?;
    let outcome = walk(&workspace, &limits.walk)?;
    let mut observed = ObservedFiles::default();
    let mut extractions = extraction::Pending::new(store.existing_extractions()?, limits, started);
    for file in outcome.files {
        observed.record(&workspace.root, file, limits, &mut extractions)?;
    }
    let files_indexed = observed.files.len();
    let (generation, maintenance) = store.publish_with_extractions(
        workspace.revision.as_ref(),
        observed.files,
        &extractions.new,
        &extractions.reused,
        &current_extractor_ids(),
    )?;
    Ok(IndexReport {
        generation,
        revision: workspace.revision,
        files_indexed,
        oversized: observed.oversized,
        skipped: outcome.skipped,
        unreadable: observed.unreadable,
        changed_during_index: observed.changed,
        extraction: extractions.counts,
        maintenance_warnings: maintenance.warnings,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

fn create_index_dir(workspace: &Workspace) -> Result<PathBuf, IndexError> {
    let directory = workspace.index_dir();
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(&directory)
        .map_err(|source| IndexError::io(&directory, source))?;
    check_type(&directory, true)?;
    Ok(directory)
}

fn lock_index(directory: &Path) -> Result<File, IndexError> {
    let path = directory.join(LOCK_FILE);
    #[cfg(not(unix))]
    check_type(&path, false)?;
    let file = open_lock_file(&path).map_err(|source| IndexError::io(&path, source))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(IndexError::IndexLocked),
        Err(TryLockError::Error(source)) => Err(IndexError::io(&path, source)),
    }
}

fn open_store(workspace: &Workspace, directory: &Path) -> Result<(PathBuf, Store), IndexError> {
    let root = workspace
        .root
        .to_str()
        .ok_or_else(|| IndexError::InvalidRoot(workspace.root.clone()))?;
    let path = directory.join(DATABASE_FILE);
    check_type(&path, false)?;
    let mut store = Store::open(&path)?;
    let stored = store.bind_root(root)?;
    if stored != root {
        return Err(IndexError::RootMismatch {
            stored,
            actual: workspace.root.clone(),
            index_dir: directory.to_owned(),
        });
    }
    Ok((path, store))
}

fn check_type(path: &Path, directory: bool) -> Result<bool, IndexError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(IndexError::io(path, error)),
    };
    if (directory && metadata.is_dir()) || (!directory && metadata.is_file()) {
        return Ok(true);
    }
    Err(IndexError::UnexpectedType {
        path: path.to_owned(),
        expected: if directory {
            "directory"
        } else {
            "regular file"
        },
    })
}
