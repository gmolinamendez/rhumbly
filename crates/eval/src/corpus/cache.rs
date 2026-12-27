use super::Repository;
use crate::EvalError;
use std::{
    fs::{self, DirBuilder},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

pub(crate) struct Cache(PathBuf);

impl Cache {
    pub(crate) fn open(explicit: Option<&Path>) -> Result<Self, EvalError> {
        let root = match explicit {
            Some(path) if path.is_absolute() => path.to_owned(),
            Some(_) => return Err(EvalError::Invalid("--cache must be absolute".into())),
            None => default_root()?,
        };
        private_directory_builder(true).create(&root)?;
        Ok(Self(root.canonicalize()?))
    }

    pub(crate) fn root(&self) -> &Path {
        &self.0
    }

    pub(super) fn repository_path(&self, repo: &Repository) -> PathBuf {
        self.0.join("repos").join(&repo.id)
    }

    pub(crate) fn repository(&self, repo: &Repository) -> Result<PathBuf, EvalError> {
        self.directory_entry("repos", repo)
    }

    pub(crate) fn directory_entry(
        &self,
        parent: &str,
        repo: &Repository,
    ) -> Result<PathBuf, EvalError> {
        let path = self.0.join(parent).join(&repo.id);
        ensure_directory(&self.0.join(parent))?;
        directory_exists(&path)?;
        Ok(path)
    }

    pub(crate) fn file(&self, parent: &str, name: &str) -> Result<PathBuf, EvalError> {
        let dir = self.0.join(parent);
        ensure_directory(&dir)?;
        let path = dir.join(name);
        regular_or_missing(&path)?;
        Ok(path)
    }
}

fn default_root() -> Result<PathBuf, EvalError> {
    let absolute = |key| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute("XDG_CACHE_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".cache")))
        .map(|base| base.join("rhumbly-eval"))
        .ok_or_else(|| EvalError::Invalid("no absolute cache root; supply --cache".into()))
}

fn private_directory_builder(recursive: bool) -> DirBuilder {
    let mut builder = DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

/// Creates one cache directory readable only by the current user.
pub(crate) fn create_private_directory(path: &Path) -> io::Result<()> {
    private_directory_builder(false).create(path)
}

pub(crate) fn ensure_directory(path: &Path) -> Result<(), EvalError> {
    match create_private_directory(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists && directory_exists(path)? => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn directory_exists(path: &Path) -> Result<bool, EvalError> {
    entry_exists(path, |kind| kind.is_dir())
}

pub(crate) fn regular_or_missing(path: &Path) -> Result<bool, EvalError> {
    entry_exists(path, |kind| kind.is_file())
}

fn entry_exists(
    path: &Path,
    allowed: impl FnOnce(fs::FileType) -> bool,
) -> Result<bool, EvalError> {
    match path.symlink_metadata() {
        Ok(metadata) if allowed(metadata.file_type()) => Ok(true),
        Ok(_) => Err(EvalError::Invalid(format!(
            "unexpected file type at {path:?} (symlinks are refused)"
        ))),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}
