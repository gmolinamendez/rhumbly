use super::StatusPathsError;
use crate::IndexError;
use rhumbly_core::RelativePath;
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

/// Refuses any path whose component or ancestor is a symlink leaving `root`,
/// before any file content or index state is read.
pub(super) fn reject_symlink_escapes(
    root: &Path,
    paths: &[RelativePath],
) -> Result<(), StatusPathsError> {
    for path in paths {
        check_path(root, path)?;
    }
    Ok(())
}

fn check_path(root: &Path, path: &RelativePath) -> Result<(), StatusPathsError> {
    let mut current = root.to_path_buf();
    let mut depth = 0usize;
    let mut components = path.as_str().split('/').peekable();
    while let Some(component) = components.next() {
        current.push(component);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(());
            }
            Err(source) => {
                return Err(StatusPathsError::Index(IndexError::Io {
                    path: current,
                    source,
                }));
            }
        };
        if metadata.file_type().is_symlink() {
            current = verify_symlink(root, path, &current, depth)?;
            if components.peek().is_some() && !current.is_dir() {
                return Ok(());
            }
            depth = relative_depth(root, &current);
            continue;
        }
        if !metadata.is_dir() {
            return Ok(());
        }
        depth += 1;
    }
    Ok(())
}

fn verify_symlink(
    root: &Path,
    path: &RelativePath,
    link: &Path,
    parent_depth: usize,
) -> Result<PathBuf, StatusPathsError> {
    if let Ok(resolved) = fs::canonicalize(link) {
        if !resolved.starts_with(root) {
            return Err(StatusPathsError::SymlinkEscape(path.clone()));
        }
        return Ok(resolved);
    }
    let target = fs::read_link(link).map_err(|source| {
        StatusPathsError::Index(IndexError::Io {
            path: link.to_path_buf(),
            source,
        })
    })?;
    if target.is_absolute() {
        if !target.starts_with(root) {
            return Err(StatusPathsError::SymlinkEscape(path.clone()));
        }
        return Ok(target);
    }
    if relative_escapes(parent_depth, &target) {
        return Err(StatusPathsError::SymlinkEscape(path.clone()));
    }
    Ok(link.to_path_buf())
}

fn relative_escapes(parent_depth: usize, target: &Path) -> bool {
    let mut depth = parent_depth;
    for component in target.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            Component::Normal(_) => depth += 1,
            Component::RootDir | Component::Prefix(_) => return true,
        }
    }
    false
}

fn relative_depth(root: &Path, resolved: &Path) -> usize {
    resolved
        .strip_prefix(root)
        .map_or(0, |tail| tail.components().count())
}
