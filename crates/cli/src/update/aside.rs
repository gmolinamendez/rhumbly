//! Moves a running executable out of cargo's way. Windows lets a running executable be renamed
//! but not overwritten.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

/// The renamed running executable. A plain copy stays at the original path, so an interrupted
/// update never leaves the user without a binary.
pub(super) struct Aside {
    executable: PathBuf,
    moved: PathBuf,
}

impl Aside {
    pub(super) fn create(executable: &Path) -> io::Result<Self> {
        let mut name = leftover_prefix(executable);
        name.push(std::process::id().to_string());
        let moved = executable.with_file_name(name);
        fs::rename(executable, &moved)?;
        let aside = Self {
            executable: executable.to_path_buf(),
            moved,
        };
        if let Err(error) = fs::copy(&aside.moved, executable) {
            aside.restore()?;
            return Err(error);
        }
        Ok(aside)
    }

    /// Puts the original file back after a failed install.
    pub(super) fn restore(&self) -> io::Result<()> {
        fs::rename(&self.moved, &self.executable).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "could not restore {:?}; the previous binary is at {:?}: {error}",
                    self.executable, self.moved
                ),
            )
        })
    }
}

/// Deletes files that earlier updates moved aside. A file that a process still runs stays.
pub(super) fn remove_leftovers(executable: &Path) {
    let prefix = leftover_prefix(executable);
    let Some(Ok(entries)) = executable.parent().map(fs::read_dir) else {
        return;
    };
    for entry in entries.flatten() {
        // Only names that `Aside::create` makes: the prefix followed by a process ID.
        let is_leftover = entry
            .file_name()
            .as_encoded_bytes()
            .strip_prefix(prefix.as_encoded_bytes())
            .is_some_and(|id| !id.is_empty() && id.iter().all(u8::is_ascii_digit));
        if is_leftover {
            // Best effort: the next update tries again.
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn leftover_prefix(executable: &Path) -> OsString {
    let mut prefix = executable.file_name().unwrap_or_default().to_os_string();
    prefix.push(".old-");
    prefix
}
