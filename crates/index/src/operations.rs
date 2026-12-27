use crate::{DATABASE_FILE, IndexError, check_type, lock_index};
use rhumbly_store::{DoctorReport, GcOptions, GcReport, Store, StoreError};
use rhumbly_workspace::{Workspace, discover};
use std::path::{Path, PathBuf};

/// Inspects a discovered workspace's private index without writing.
pub fn doctor(start: &Path) -> Result<DoctorReport, IndexError> {
    let (workspace, path, _) = resolve_index(start)?;
    Ok(Store::doctor(&path, &workspace.root))
}

/// Collects garbage from the workspace's index. Real runs hold the workspace writer lock.
pub fn gc(start: &Path, options: GcOptions) -> Result<GcReport, IndexError> {
    let (workspace, path, exists) = resolve_index(start)?;
    if !exists {
        return Err(StoreError::NotInitialized.into());
    }
    let _lock = if options.dry_run {
        None
    } else {
        Some(lock_index(&workspace.index_dir())?)
    };
    Ok(Store::gc(&path, &workspace.root, options)?)
}

fn resolve_index(start: &Path) -> Result<(Workspace, PathBuf, bool), IndexError> {
    let workspace = discover(start)?;
    let directory = workspace.index_dir();
    let path = directory.join(DATABASE_FILE);
    let exists = check_type(&directory, true)? && check_type(&path, false)?;
    Ok((workspace, path, exists))
}
