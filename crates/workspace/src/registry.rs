//! Explicit multi-repository registry with bounded, deterministic JSON persistence (FR-01).

mod io;

pub use rhumbly_core::RepoId;

use crate::{WorkspaceError, WorkspaceKind, discover};
use rhumbly_core::CoreError;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io as std_io,
    path::{Path, PathBuf},
};
use thiserror::Error;

/// Current persisted registry schema version.
pub const REGISTRY_SCHEMA_VERSION: u32 = 1;

/// Maximum number of repositories permitted in one registry.
pub const MAX_REGISTERED_REPOS: usize = 256;

/// Maximum size in bytes of a persisted registry file (256 KiB).
pub const MAX_REGISTRY_FILE_BYTES: u64 = 256 * 1024;

const MAX_LABEL_BYTES: usize = 256;

/// Kind of explicitly registered workspace root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoKind {
    /// A Git repository or worktree.
    Git,
    /// A non-Git plain directory.
    Directory,
}

impl RepoKind {
    /// Returns the stable wire label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::Directory => "directory",
        }
    }
}

/// One explicitly registered repository or directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredRepo {
    /// Stable repository identifier scoped to this registry.
    pub id: RepoId,
    /// Canonical filesystem root directory.
    pub root: PathBuf,
    /// Whether the root is a Git repository or plain directory.
    pub kind: RepoKind,
    /// Optional human-readable label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Errors produced while validating, loading, modifying, or saving a registry.
#[derive(Debug, Error)]
pub enum RegistryError {
    /// A core value failed validation.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// Workspace discovery failed on the candidate repository root.
    #[error("workspace discovery failed for candidate root")]
    Workspace(#[from] WorkspaceError),
    /// Filesystem I/O failed.
    #[error("could not access registry path {:?}", rhumbly_core::simplified(path))]
    Io {
        /// Path involved in the failure.
        path: PathBuf,
        /// Underlying filesystem error.
        #[source]
        source: std_io::Error,
    },
    /// Registry JSON was malformed or contained unknown fields.
    #[error("invalid registry JSON in {:?}", rhumbly_core::simplified(path))]
    InvalidJson {
        /// Path to the registry file.
        path: PathBuf,
        /// JSON deserialization error.
        #[source]
        source: serde_json::Error,
    },
    /// The persisted schema version is not supported.
    #[error("unsupported registry schema version {0}; expected {REGISTRY_SCHEMA_VERSION}")]
    UnsupportedSchemaVersion(u32),
    /// A symlinked registry file or repository root was rejected.
    #[error("symlinked path is not allowed: {:?}", rhumbly_core::simplified(.0))]
    SymlinkNotAllowed(PathBuf),
    /// The candidate root is not a directory.
    #[error("path is not a directory: {:?}", rhumbly_core::simplified(.0))]
    NotDirectory(PathBuf),
    /// The registry path is not a regular file.
    #[error("path is not a regular file: {:?}", rhumbly_core::simplified(.0))]
    NotRegularFile(PathBuf),
    /// The registry file exceeds [`MAX_REGISTRY_FILE_BYTES`].
    #[error(
        "registry file {:?} exceeds maximum size of {max_bytes} bytes",
        rhumbly_core::simplified(path)
    )]
    FileTooLarge {
        /// Path to the oversized file.
        path: PathBuf,
        /// Configured limit in bytes.
        max_bytes: u64,
    },
    /// The registry already contains [`MAX_REGISTERED_REPOS`] entries.
    #[error("registry exceeds maximum of {max} repositories")]
    TooManyRepos {
        /// Maximum allowed entries.
        max: usize,
    },
    /// A repository with the same identifier is already registered.
    #[error("repository identifier {0:?} is already registered")]
    DuplicateRepoId(RepoId),
    /// No registered repository matched the requested identifier.
    #[error("repository identifier {0:?} is not registered")]
    RepoNotFound(RepoId),
    /// A persisted repository entry had an invalid root path.
    #[error("invalid registered repository root {:?}", rhumbly_core::simplified(.0))]
    InvalidRegisteredRoot(PathBuf),
    /// A repository label violated formatting or length bounds.
    #[error("invalid repository label")]
    InvalidLabel,
}

impl RegistryError {
    pub(super) fn io(path: &Path, source: std_io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}

/// Deterministic, bounded registry of explicit Git repositories and plain directories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoRegistry {
    repos: BTreeMap<RepoId, RegisteredRepo>,
}

impl RepoRegistry {
    /// Creates an empty in-memory registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads and validates an existing registry JSON file, refusing symlinks and oversized files.
    pub fn load(path: &Path) -> Result<Self, RegistryError> {
        io::load_registry(path)
    }

    /// Loads an existing registry file, or returns an empty registry when the file does not exist.
    pub fn load_or_new(path: &Path) -> Result<Self, RegistryError> {
        io::load_or_new_registry(path)
    }

    /// Persists the registry deterministically using an owner-only atomic temp-file rename.
    pub fn save(&self, path: &Path) -> Result<(), RegistryError> {
        io::save_registry(self, path)
    }

    /// Validates, canonicalizes, and registers a Git repository or plain directory.
    pub fn register(
        &mut self,
        id: RepoId,
        root: &Path,
        label: Option<String>,
    ) -> Result<&RegisteredRepo, RegistryError> {
        if self.repos.contains_key(&id) {
            return Err(RegistryError::DuplicateRepoId(id));
        }
        if self.repos.len() >= MAX_REGISTERED_REPOS {
            return Err(RegistryError::TooManyRepos {
                max: MAX_REGISTERED_REPOS,
            });
        }
        if let Some(ref text) = label {
            validate_label(text)?;
        }
        let (canonical, kind) = validate_and_inspect_root(root)?;
        let entry = RegisteredRepo {
            id: id.clone(),
            root: canonical,
            kind,
            label,
        };
        self.repos.insert(id.clone(), entry);
        self.repos.get(&id).ok_or(RegistryError::RepoNotFound(id))
    }

    /// Removes a registered repository by identifier.
    pub fn unregister(&mut self, id: &RepoId) -> Result<RegisteredRepo, RegistryError> {
        self.repos
            .remove(id)
            .ok_or_else(|| RegistryError::RepoNotFound(id.clone()))
    }

    /// Returns all registered repositories ordered deterministically by [`RepoId`].
    pub fn list(&self) -> Vec<&RegisteredRepo> {
        self.repos.values().collect()
    }

    /// Resolves a registered repository by identifier.
    pub fn resolve(&self, id: &RepoId) -> Option<&RegisteredRepo> {
        self.repos.get(id)
    }

    /// Returns the number of registered repositories.
    pub fn len(&self) -> usize {
        self.repos.len()
    }

    /// Returns `true` when no repositories are registered.
    pub fn is_empty(&self) -> bool {
        self.repos.is_empty()
    }

    pub(super) fn from_persisted(repos: Vec<RegisteredRepo>) -> Result<Self, RegistryError> {
        if repos.len() > MAX_REGISTERED_REPOS {
            return Err(RegistryError::TooManyRepos {
                max: MAX_REGISTERED_REPOS,
            });
        }
        let mut map = BTreeMap::new();
        for repo in repos {
            validate_persisted_repo(&repo)?;
            if map.contains_key(&repo.id) {
                return Err(RegistryError::DuplicateRepoId(repo.id));
            }
            map.insert(repo.id.clone(), repo);
        }
        Ok(Self { repos: map })
    }
}

fn validate_label(label: &str) -> Result<(), RegistryError> {
    if label.is_empty()
        || label.len() > MAX_LABEL_BYTES
        || label
            .bytes()
            .any(|byte| byte == 0 || byte.is_ascii_control())
    {
        return Err(RegistryError::InvalidLabel);
    }
    Ok(())
}

fn validate_persisted_repo(repo: &RegisteredRepo) -> Result<(), RegistryError> {
    if repo.root.as_os_str().is_empty()
        || !repo.root.is_absolute()
        || repo.root.to_string_lossy().contains('\0')
    {
        return Err(RegistryError::InvalidRegisteredRoot(repo.root.clone()));
    }
    if let Some(ref label) = repo.label {
        validate_label(label)?;
    }
    Ok(())
}

fn validate_and_inspect_root(root: &Path) -> Result<(PathBuf, RepoKind), RegistryError> {
    let clean = root.components().as_path();
    if clean.as_os_str().is_empty() {
        return Err(RegistryError::NotDirectory(root.to_owned()));
    }
    let metadata = fs::symlink_metadata(clean).map_err(|error| RegistryError::io(root, error))?;
    if metadata.file_type().is_symlink() {
        return Err(RegistryError::SymlinkNotAllowed(root.to_owned()));
    }
    if !metadata.is_dir() {
        return Err(RegistryError::NotDirectory(root.to_owned()));
    }
    let canonical = fs::canonicalize(clean).map_err(|error| RegistryError::io(root, error))?;
    let canonical_meta =
        fs::symlink_metadata(&canonical).map_err(|error| RegistryError::io(&canonical, error))?;
    if canonical_meta.file_type().is_symlink() {
        return Err(RegistryError::SymlinkNotAllowed(canonical));
    }
    if !canonical_meta.is_dir() {
        return Err(RegistryError::NotDirectory(canonical));
    }
    let workspace = discover(&canonical)?;
    let kind = match workspace.kind {
        WorkspaceKind::Git { .. } => RepoKind::Git,
        WorkspaceKind::Plain => RepoKind::Directory,
    };
    Ok((canonical, kind))
}
