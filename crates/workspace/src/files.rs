use rhumbly_core::RelativePath;

pub(crate) mod directories;
mod path;
mod presence;
pub use path::open_regular_path_no_follow;
pub use presence::{EntryPresence, PathPresence, entry_presence, path_presence};
#[cfg(unix)]
use rustix::{
    fs::{AtFlags, CWD, FileType, Mode, OFlags, openat, statat},
    io::Errno,
};
#[cfg(not(unix))]
use std::fs;
use std::{
    fs::{File, Metadata},
    io,
    path::Path,
    time::UNIX_EPOCH,
};

/// Opens a workspace-relative regular file, returning `None` for missing paths,
/// symlink components, or non-regular entries.
///
/// The workspace root must be a canonical directory. A root symlink or
/// non-directory returns `InvalidInput`.
///
/// On Unix, the workspace root anchors the descriptor-relative walk. The final
/// open is nonblocking so a FIFO cannot stall it. `O_NONBLOCK` is retained
/// because it has no effect on regular-file reads.
/// On non-Unix platforms, pathname checks can race parent replacement or a
/// swap to a blocking special file where supported by the platform.
pub fn open_regular_file(root: &Path, path: &RelativePath) -> io::Result<Option<File>> {
    Ok(open_regular(root, path)?.map(|(file, _)| file))
}

/// Reads a symlink's stored target without following the link or its ancestors.
#[cfg(unix)]
pub fn read_workspace_symlink(root: &Path, path: &RelativePath) -> io::Result<Option<Vec<u8>>> {
    let (parent, name) = path
        .as_str()
        .rsplit_once('/')
        .unwrap_or(("", path.as_str()));
    let directory = match directories::open_directory(root, parent) {
        Ok(directory) => directory,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    match rustix::fs::readlinkat(&directory, name, Vec::new()) {
        Ok(target) => Ok(Some(target.into_bytes())),
        Err(Errno::INVAL | Errno::NOENT) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Returns metadata for a regular file beneath a canonical workspace root.
/// On Unix, metadata is read from the file opened by the descriptor-relative
/// walk. On other platforms, the pathname checks can race replacement.
/// A root symlink or non-directory returns `InvalidInput`.
pub fn stat_regular_file(root: &Path, path: &RelativePath) -> io::Result<Option<Metadata>> {
    #[cfg(unix)]
    {
        Ok(open_regular(root, path)?.map(|(_, metadata)| metadata))
    }
    #[cfg(not(unix))]
    {
        regular_file_metadata(root, path)
    }
}

fn invalid_root() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "workspace root must be a canonical directory",
    )
}

#[cfg(unix)]
const DIRECTORY_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[cfg(unix)]
fn open_regular(root: &Path, path: &RelativePath) -> io::Result<Option<(File, Metadata)>> {
    // Strip trailing separators and `/.` so they cannot bypass O_NOFOLLOW.
    let root = root.components().as_path();
    let mut directory = match openat(CWD, root, DIRECTORY_FLAGS, Mode::empty()) {
        Ok(directory) => directory,
        Err(Errno::LOOP | Errno::NOTDIR) => return Err(invalid_root()),
        Err(error) => return Err(error.into()),
    };
    let (parents, name) = path
        .as_str()
        .rsplit_once('/')
        .unwrap_or(("", path.as_str()));
    for component in parents.split('/').filter(|component| !component.is_empty()) {
        let Some(parent) = open_present(openat(
            &directory,
            component,
            DIRECTORY_FLAGS,
            Mode::empty(),
        ))?
        else {
            return Ok(None);
        };
        directory = parent;
    }
    open_regular_at(&directory, name)
}

#[cfg(unix)]
fn open_regular_at(
    directory: &rustix::fd::OwnedFd,
    name: &str,
) -> io::Result<Option<(File, Metadata)>> {
    // Skip a NOCTTY regression test because it needs a session without a
    // controlling terminal and access to an unclaimed terminal device.
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC | OFlags::NOCTTY;
    let file = match open_present(openat(directory, name, flags, Mode::empty())) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(None),
        // Some special entries, such as sockets, fail to open. Classify them
        // relative to the same directory without following links or retrying.
        Err(_)
            if statat(directory, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|stat| {
                FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
            }) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let file = File::from(file);
    let metadata = file.metadata()?;
    Ok(metadata.is_file().then_some((file, metadata)))
}

#[cfg(unix)]
fn open_present<T>(result: rustix::io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Err(Errno::LOOP) => Ok(None),
        other => present(other.map_err(io::Error::from)),
    }
}

#[cfg(not(unix))]
fn open_regular(root: &Path, path: &RelativePath) -> io::Result<Option<(File, Metadata)>> {
    if regular_file_metadata(root, path)?.is_none() {
        return Ok(None);
    }
    let candidate = root.join(path.as_str());
    let file = match present(open_options_no_follow().read(true).open(&candidate)) {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(None),
        Err(_)
            if candidate
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_symlink()) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    Ok(metadata.is_file().then_some((file, metadata)))
}

// Pathname fallback. The separate checks can race a concurrent replacement.
#[cfg(not(unix))]
fn regular_file_metadata(root: &Path, path: &RelativePath) -> io::Result<Option<Metadata>> {
    if !root.components().as_path().symlink_metadata()?.is_dir() {
        return Err(invalid_root());
    }
    let mut candidate = root.to_owned();
    let mut components = path.as_str().split('/').peekable();
    while let Some(component) = components.next() {
        candidate.push(component);
        let Some(metadata) = present(fs::symlink_metadata(&candidate))? else {
            return Ok(None);
        };
        if components.peek().is_none() {
            return Ok(metadata.is_file().then_some(metadata));
        }
        if !metadata.is_dir() {
            return Ok(None);
        }
    }
    Ok(None)
}

/// Opens or creates a regular lock file without truncating it. On Unix the
/// directory and lock filename are opened with symlink following disabled.
/// New locks use mode `0600` (subject to the umask). An existing lock keeps its
/// mode. On Windows the final component is opened without following symlinks.
pub fn open_lock_file(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    let file = open_lock_at(path)?;
    #[cfg(not(unix))]
    let file = open_options_no_follow()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular lock file",
        ));
    }
    Ok(file)
}

#[cfg(unix)]
fn open_lock_at(path: &Path) -> io::Result<File> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing lock filename"))?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    let directory = openat(
        CWD,
        parent.unwrap_or(Path::new(".")),
        DIRECTORY_FLAGS,
        Mode::empty(),
    )?;
    let flags = OFlags::RDWR
        | OFlags::CREATE
        | OFlags::NOFOLLOW
        | OFlags::CLOEXEC
        | OFlags::NOCTTY
        | OFlags::NONBLOCK;
    Ok(File::from(openat(
        &directory,
        name,
        flags,
        Mode::RUSR | Mode::WUSR,
    )?))
}

#[cfg(not(unix))]
fn open_options_no_follow() -> fs::OpenOptions {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;

        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let mut options = fs::OpenOptions::new();
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        options
    }
    #[cfg(not(windows))]
    fs::OpenOptions::new()
}

fn present<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if names_nothing(error.kind()) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether a lookup failed because no file or link can be at that path. Windows rejects a name
/// it forbids instead of reporting it missing.
#[must_use]
pub fn names_nothing(kind: io::ErrorKind) -> bool {
    matches!(kind, io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
        || (cfg!(windows) && kind == io::ErrorKind::InvalidFilename)
}

/// Returns a file's size and signed nanoseconds since the Unix epoch.
pub fn stamps(metadata: &Metadata) -> io::Result<(u64, i64)> {
    let modified = metadata.modified()?;
    let nanos = match modified.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            i128::from(duration.as_secs()) * 1_000_000_000 + i128::from(duration.subsec_nanos())
        }
        Err(error) => {
            let duration = error.duration();
            -(i128::from(duration.as_secs()) * 1_000_000_000 + i128::from(duration.subsec_nanos()))
        }
    };
    let nanos =
        i64::try_from(nanos).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok((metadata.len(), nanos))
}
