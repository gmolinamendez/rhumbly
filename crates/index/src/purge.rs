use crate::{IndexError, lock_index};
use rhumbly_workspace::{Workspace, discover};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const INDEX_FILES: [&str; 3] = ["index.sqlite", "index.sqlite-wal", "index.sqlite-shm"];

/// Removes only the index database and its SQLite sidecars for a discovered workspace.
///
/// The workspace's Rhumbly lock is held during removal and intentionally retained so
/// concurrent indexers continue to synchronize on the same lock inode.
pub fn purge(start: &Path) -> Result<bool, IndexError> {
    let workspace = discover(start)?;
    let directory = workspace.index_dir();
    validate_location(&workspace, &directory)?;
    let metadata = match fs::symlink_metadata(&directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(source) => return Err(IndexError::io(&directory, source)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(IndexError::UnsafePurgePath(directory));
    }
    if fs::canonicalize(&directory).map_err(|source| IndexError::io(&directory, source))?
        != directory
    {
        return Err(IndexError::UnsafePurgePath(directory));
    }

    let database = directory.join("index.sqlite");
    match fs::symlink_metadata(&database) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(IndexError::UnsafePurgePath(database));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(source) => return Err(IndexError::io(&database, source)),
    }

    let _lock = lock_index(&directory)?;
    for filename in INDEX_FILES {
        let path = directory.join(filename);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                return Err(IndexError::UnsafePurgePath(path));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(IndexError::io(&path, source)),
        }
    }
    let mut removed_database = false;
    for filename in INDEX_FILES {
        let path = directory.join(filename);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                return Err(IndexError::UnsafePurgePath(path));
            }
            Ok(_) => {
                fs::remove_file(&path).map_err(|source| IndexError::io(&path, source))?;
                removed_database |= filename == "index.sqlite";
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(IndexError::io(&path, source)),
        }
    }
    Ok(removed_database)
}

fn validate_location(workspace: &Workspace, directory: &Path) -> Result<(), IndexError> {
    let (parent, name) = match &workspace.git_dir {
        Some(git_dir) => (git_dir.as_path(), "rhumbly"),
        None => (workspace.root.as_path(), ".rhumbly"),
    };
    let expected = parent.join(name);
    let canonical_parent =
        fs::canonicalize(parent).map_err(|source| IndexError::io(parent, source))?;
    if directory != expected || canonical_parent.join(name) != directory {
        return Err(IndexError::UnsafePurgePath(PathBuf::from(directory)));
    }
    Ok(())
}
