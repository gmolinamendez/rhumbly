//! Private disposable directories for fixture snapshots and metadata probes.
use std::{
    fs::{self, DirBuilder},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn create() -> io::Result<Self> {
        let base = std::env::temp_dir().canonicalize()?;
        if base
            .ancestors()
            .any(|parent| parent.join(".git").symlink_metadata().is_ok())
        {
            return Err(io::Error::other("evaluation scratch must be outside Git"));
        }
        Self::create_in(&base)
    }

    pub(crate) fn create_in(base: &Path) -> io::Result<Self> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut directory = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut directory, 0o700);
        for _ in 0..16 {
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!(
                "rhumbly-eval-{}-{stamp}-{sequence}",
                std::process::id()
            ));
            match directory.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other(
            "could not allocate evaluation scratch directory",
        ))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
