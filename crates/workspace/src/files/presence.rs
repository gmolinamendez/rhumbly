//! No-follow presence checks for workspace-relative paths.
#[cfg(unix)]
use super::DIRECTORY_FLAGS;
#[cfg(not(unix))]
use super::present;
use rhumbly_core::RelativePath;
#[cfg(unix)]
use rustix::{
    fs::{AtFlags, CWD, FileType, Mode, openat, statat},
    io::Errno,
};
#[cfg(not(unix))]
use std::fs;
use std::{io, path::Path};

/// The final path, or an ancestor that prevents a no-follow lookup.
#[derive(Clone, Copy)]
pub enum PathPresence {
    Missing,
    RegularFile,
    Unsupported,
}

/// No-follow classification of a workspace-relative path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryPresence {
    Missing,
    RegularFile,
    Directory,
    Other,
}

/// Checks whether a path is absent without following symlinks.
#[cfg(unix)]
pub fn path_presence(root: &Path, path: &RelativePath) -> io::Result<PathPresence> {
    let mut directory = openat(
        CWD,
        root.components().as_path(),
        DIRECTORY_FLAGS,
        Mode::empty(),
    )?;
    let mut components = path.as_str().split('/').peekable();
    while let Some(component) = components.next() {
        let stat = match statat(&directory, component, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return Ok(PathPresence::Missing),
            Err(error) => return Err(error.into()),
        };
        let kind = FileType::from_raw_mode(stat.st_mode);
        if components.peek().is_none() {
            return Ok(if kind == FileType::RegularFile {
                PathPresence::RegularFile
            } else {
                PathPresence::Unsupported
            });
        }
        if kind != FileType::Directory {
            return Ok(PathPresence::Unsupported);
        }
        directory = openat(&directory, component, DIRECTORY_FLAGS, Mode::empty())?;
    }
    Ok(PathPresence::Unsupported)
}

/// Pathname fallback. Parent checks can race concurrent replacement.
#[cfg(not(unix))]
pub fn path_presence(root: &Path, path: &RelativePath) -> io::Result<PathPresence> {
    let mut candidate = root.to_owned();
    let mut components = path.as_str().split('/').peekable();
    while let Some(component) = components.next() {
        candidate.push(component);
        let Some(metadata) = present(fs::symlink_metadata(&candidate))? else {
            return Ok(PathPresence::Missing);
        };
        if components.peek().is_none() {
            return Ok(if metadata.is_file() {
                PathPresence::RegularFile
            } else {
                PathPresence::Unsupported
            });
        }
        if !metadata.is_dir() {
            return Ok(PathPresence::Unsupported);
        }
    }
    Ok(PathPresence::Unsupported)
}

/// Classifies a workspace-relative path without following symlinks.
#[cfg(unix)]
pub fn entry_presence(root: &Path, path: &RelativePath) -> io::Result<EntryPresence> {
    let mut directory = openat(
        CWD,
        root.components().as_path(),
        DIRECTORY_FLAGS,
        Mode::empty(),
    )?;
    let mut components = path.as_str().split('/').peekable();
    while let Some(component) = components.next() {
        let stat = match statat(&directory, component, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(Errno::NOENT | Errno::NOTDIR) => return Ok(EntryPresence::Missing),
            Err(error) => return Err(error.into()),
        };
        let kind = FileType::from_raw_mode(stat.st_mode);
        if components.peek().is_none() {
            return Ok(match kind {
                FileType::RegularFile => EntryPresence::RegularFile,
                FileType::Directory => EntryPresence::Directory,
                _ => EntryPresence::Other,
            });
        }
        match kind {
            FileType::Directory => {
                directory = openat(&directory, component, DIRECTORY_FLAGS, Mode::empty())?;
            }
            FileType::Symlink => return Ok(EntryPresence::Other),
            _ => return Ok(EntryPresence::Missing),
        }
    }
    Ok(EntryPresence::Other)
}

/// Pathname fallback. Parent checks can race concurrent replacement.
#[cfg(not(unix))]
pub fn entry_presence(root: &Path, path: &RelativePath) -> io::Result<EntryPresence> {
    let mut candidate = root.to_owned();
    let mut components = path.as_str().split('/').peekable();
    while let Some(component) = components.next() {
        candidate.push(component);
        let Some(metadata) = present(fs::symlink_metadata(&candidate))? else {
            return Ok(EntryPresence::Missing);
        };
        let file_type = metadata.file_type();
        if components.peek().is_none() {
            return Ok(if file_type.is_symlink() {
                EntryPresence::Other
            } else if file_type.is_file() {
                EntryPresence::RegularFile
            } else if file_type.is_dir() {
                EntryPresence::Directory
            } else {
                EntryPresence::Other
            });
        }
        if file_type.is_symlink() {
            return Ok(EntryPresence::Other);
        }
        if !file_type.is_dir() {
            return Ok(EntryPresence::Missing);
        }
    }
    Ok(EntryPresence::Other)
}
