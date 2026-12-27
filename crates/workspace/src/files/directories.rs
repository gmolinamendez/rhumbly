//! Bounded, no-follow enumeration and entry classification.
use std::{io, path::Path};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    Directory,
    File,
    Other,
}

#[cfg(unix)]
use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, openat, statat};

#[cfg(unix)]
pub(super) fn open_directory(root: &Path, relative: &str) -> io::Result<rustix::fd::OwnedFd> {
    use super::DIRECTORY_FLAGS;
    let mut dir = openat(CWD, root, DIRECTORY_FLAGS, Mode::empty())?;
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        dir = openat(&dir, part, DIRECTORY_FLAGS, Mode::empty())?;
    }
    Ok(dir)
}

#[cfg(unix)]
pub(crate) fn kind(root: &Path, parent: &str, name: &str) -> io::Result<EntryKind> {
    let dir = open_directory(root, parent)?;
    let stat = statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(match FileType::from_raw_mode(stat.st_mode) {
        FileType::Directory => EntryKind::Directory,
        FileType::RegularFile => EntryKind::File,
        _ => EntryKind::Other,
    })
}

/// At most budget + 1 entries are examined. An over-budget directory is skipped
/// as a whole so the result does not depend on the filesystem's iteration order.
#[cfg(unix)]
pub(crate) fn names(
    root: &Path,
    relative: &str,
    budget: &mut usize,
) -> io::Result<Option<Vec<String>>> {
    let mut dir = Dir::new(open_directory(root, relative)?)?;
    let mut names = Vec::new();
    while let Some(entry) = dir.read() {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if matches!(name, b"." | b"..") {
            continue;
        }
        if !charge(budget) {
            return Ok(None);
        }
        if let Ok(name) = std::str::from_utf8(name) {
            names.push(name.to_owned());
        }
    }
    names.sort_unstable();
    Ok(Some(names))
}

fn charge(budget: &mut usize) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    true
}

#[cfg(not(unix))]
fn directory(root: &Path, relative: &str) -> io::Result<std::path::PathBuf> {
    let mut path = root.to_owned();
    for part in relative.split('/').filter(|part| !part.is_empty()) {
        path.push(part);
        if !path.symlink_metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
    }
    Ok(path)
}

#[cfg(not(unix))]
pub(crate) fn kind(root: &Path, parent: &str, name: &str) -> io::Result<EntryKind> {
    let metadata = directory(root, parent)?.join(name).symlink_metadata()?;
    Ok(if metadata.is_dir() {
        EntryKind::Directory
    } else if metadata.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    })
}

#[cfg(not(unix))]
pub(crate) fn names(
    root: &Path,
    relative: &str,
    budget: &mut usize,
) -> io::Result<Option<Vec<String>>> {
    let mut names = Vec::new();
    for entry in directory(root, relative)?.read_dir()? {
        if !charge(budget) {
            return Ok(None);
        }
        if let Ok(name) = entry?.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort_unstable();
    Ok(Some(names))
}
