use crate::{DATABASE_FILE, IndexError, check_type, open_store};
use rhumbly_store::{
    CallSnapshot, PublishedSnapshot, Store, StoreError, SymbolQuery, SymbolSnapshot,
};
use rhumbly_workspace::{Workspace, discover};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The outcome of opening a workspace's published generation read-only.
#[derive(Debug)]
pub enum PublishedState<T = PublishedSnapshot> {
    /// No initialized index with a published generation exists.
    Unavailable(Workspace),
    /// The index belongs to another canonical workspace root.
    RootMismatch {
        /// The discovered workspace.
        workspace: Workspace,
        /// Index directory still bound to the other root.
        index_dir: PathBuf,
    },
    /// The pinned published generation and its file records.
    Available {
        /// The discovered workspace.
        workspace: Workspace,
        /// Generation metadata and sorted file records read in one snapshot.
        snapshot: T,
    },
}

/// Discovers the workspace and pins its published generation without writing.
pub fn read_published(start: &Path) -> Result<PublishedState, IndexError> {
    read_with(start, |_, store| store.published_snapshot())
}

/// Pins a bounded subset of the published file records for read-time extraction.
pub fn read_bounded_published(
    start: &Path,
    limit: u32,
    timeout: Duration,
) -> Result<PublishedState, IndexError> {
    let started = std::time::Instant::now();
    read_with(start, |_, store| {
        store.bounded_published_snapshot(limit, timeout.saturating_sub(started.elapsed()))
    })
}

/// Opens the published generation and reads at most `limit` matching paths with a deadline.
pub fn read_published_matching_files(
    start: &Path,
    timeout: Duration,
    limit: usize,
    matches: impl Fn(&str) -> bool,
    lookup: Option<&dyn Fn(&str) -> bool>,
) -> Result<PublishedState<(PublishedSnapshot, bool)>, IndexError> {
    let started = std::time::Instant::now();
    read_with(start, |_, store| {
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(StoreError::Interrupted);
        }
        store.published_matching_files(remaining, limit, matches, lookup)
    })
}

/// Reads lookup candidates and coverage from one pinned published snapshot.
/// Candidate selection is interrupted once `timeout` has passed.
pub fn read_published_symbols(
    start: &Path,
    query: &SymbolQuery<'_>,
    limit: usize,
    current_extractor_ids: &[&str],
    timeout: Duration,
) -> Result<PublishedState<SymbolSnapshot>, IndexError> {
    read_with(start, |_, store| {
        store.find_symbols(query, limit, current_extractor_ids, timeout)
    })
}

/// Queries call sites and definitions under one read-only transaction.
/// A statement still running after `timeout` is interrupted with `StoreError::Interrupted`.
pub fn read_published_calls<T>(
    start: &Path,
    timeout: Duration,
    read: impl FnOnce(&Workspace, &CallSnapshot<'_>) -> Result<T, StoreError>,
) -> Result<PublishedState<T>, IndexError> {
    read_with(start, |workspace, store| {
        store.read_calls(&crate::current_extractor_ids(), timeout, |snapshot| {
            read(workspace, snapshot)
        })
    })
}

/// Pins graph metadata, extraction coverage and traversal under the same timeout.
pub fn read_published_graph<T>(
    start: &Path,
    timeout: Duration,
    read: impl FnOnce(&Workspace, &CallSnapshot<'_>) -> Result<T, StoreError>,
) -> Result<PublishedState<T>, IndexError> {
    let started = std::time::Instant::now();
    read_with(start, |workspace, store| {
        store.read_calls_with_deadline(
            &crate::current_extractor_ids(),
            timeout.saturating_sub(started.elapsed()),
            |snapshot| read(workspace, snapshot),
        )
    })
}

/// Opens the bound read-only workspace index and pins one generation for export.
pub fn read_published_export<T>(
    start: &Path,
    timeout: Duration,
    read: impl FnOnce(&Workspace, &CallSnapshot<'_>) -> Result<T, StoreError>,
) -> Result<PublishedState<T>, IndexError> {
    let started = Instant::now();
    read_with(start, |workspace, store| {
        store.read_export(
            &crate::current_extractor_ids(),
            timeout.saturating_sub(started.elapsed()),
            |snapshot| read(workspace, snapshot),
        )
    })
}

/// Pins a published call snapshot, with metadata only beyond the file cap.
pub fn read_bounded_published_calls<T>(
    start: &Path,
    timeout: Duration,
    file_cap: u64,
    read: impl FnOnce(&Workspace, &CallSnapshot<'_>) -> Result<T, StoreError>,
) -> Result<PublishedState<T>, IndexError> {
    let started = Instant::now();
    read_with_open(
        start,
        |path| Store::open_existing_with_busy_timeout(path, Duration::ZERO),
        |workspace, store| {
            store.read_calls_bounded(
                &crate::current_extractor_ids(),
                timeout.saturating_sub(started.elapsed()),
                file_cap,
                |snapshot| read(workspace, snapshot),
            )
        },
    )
}

/// Opens the workspace-bound store read-only for a reader that pins its own snapshot.
pub fn read_with<T>(
    start: &Path,
    read: impl FnOnce(&Workspace, &mut Store) -> Result<Option<T>, StoreError>,
) -> Result<PublishedState<T>, IndexError> {
    read_with_open(start, Store::open_existing, read)
}

/// Opens a published index for writing after verifying its bound root read-only.
///
/// A missing, uninitialized or foreign index fails before any write or migration.
pub fn open_published_store(workspace: &Workspace) -> Result<Store, IndexError> {
    let directory = workspace.index_dir();
    let path = directory.join(DATABASE_FILE);
    if !check_type(&directory, true)? || !check_type(&path, false)? {
        return Err(IndexError::NotIndexed);
    }
    // SQLite requires the read-only handle to close before a writer opens.
    let stored = match Store::open_existing(&path) {
        Ok(store) => store.canonical_root()?,
        Err(StoreError::NotInitialized) => None,
        Err(error) => return Err(error.into()),
    }
    .ok_or(IndexError::NotIndexed)?;
    if Some(stored.as_str()) != workspace.root.to_str() {
        return Err(IndexError::RootMismatch {
            stored,
            actual: workspace.root.clone(),
            index_dir: directory,
        });
    }
    open_store(workspace, &directory).map(|(_, store)| store)
}

fn read_with_open<T>(
    start: &Path,
    open: impl FnOnce(&Path) -> Result<Store, StoreError>,
    read: impl FnOnce(&Workspace, &mut Store) -> Result<Option<T>, StoreError>,
) -> Result<PublishedState<T>, IndexError> {
    let workspace = discover(start)?;
    let directory = workspace.index_dir();
    let path = directory.join(DATABASE_FILE);
    if !check_type(&directory, true)? || !check_type(&path, false)? {
        return Ok(PublishedState::Unavailable(workspace));
    }
    let mut store = match open(&path) {
        Ok(store) => store,
        Err(StoreError::NotInitialized) => return Ok(PublishedState::Unavailable(workspace)),
        Err(error) => return Err(error.into()),
    };
    let Some(stored_root) = store.canonical_root()? else {
        return Ok(PublishedState::Unavailable(workspace));
    };
    if Some(stored_root.as_str()) != workspace.root.to_str() {
        return Ok(PublishedState::RootMismatch {
            workspace,
            index_dir: directory,
        });
    }
    Ok(match read(&workspace, &mut store)? {
        Some(snapshot) => PublishedState::Available {
            workspace,
            snapshot,
        },
        None => PublishedState::Unavailable(workspace),
    })
}
