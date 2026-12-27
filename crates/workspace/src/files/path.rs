//! No-follow regular-file opening for explicit filesystem paths.
#[cfg(not(unix))]
use super::open_options_no_follow;
#[cfg(unix)]
use rustix::{
    fs::{CWD, Mode, OFlags, openat},
    io::Errno,
};
#[cfg(not(unix))]
use std::fs;
use std::{fs::File, io, path::Path};

/// Opens an explicit regular file path without following a leaf symlink.
///
/// On Unix, `O_NOFOLLOW` refuses a symlink at the final component atomically,
/// while allowing canonical system prefixes (such as `/var` -> `/private/var`).
/// Non-regular entries (directories, FIFOs, sockets) return `InvalidInput`.
pub fn open_regular_path_no_follow(path: &Path) -> io::Result<File> {
    let clean = path.components().as_path();
    if clean.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty file path",
        ));
    }
    #[cfg(unix)]
    let file = open_path_unix(clean)?;
    #[cfg(not(unix))]
    let file = open_path_fallback(clean)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular file",
        ));
    }
    Ok(file)
}

#[cfg(unix)]
fn open_path_unix(clean: &Path) -> io::Result<File> {
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY;
    match openat(CWD, clean, flags, Mode::empty()) {
        Ok(fd) => Ok(File::from(fd)),
        Err(Errno::LOOP) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "symlinked file path is not allowed",
        )),
        Err(error) => Err(error.into()),
    }
}

#[cfg(not(unix))]
fn open_path_fallback(clean: &Path) -> io::Result<File> {
    let metadata = fs::symlink_metadata(clean)?;
    if metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "symlinked file path is not allowed",
        ));
    }
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular file",
        ));
    }
    open_options_no_follow().read(true).open(clean)
}
