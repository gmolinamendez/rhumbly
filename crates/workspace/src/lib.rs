//! Git and plain-directory workspace discovery and file enumeration.
#![forbid(unsafe_code)]

mod files;
pub mod git;
mod lsp_config;
mod manifests;
mod path_glob;
pub mod project_xml;
pub mod registry;
pub mod rustup;
mod sibling_worktree;
mod targets;
mod topology;
mod walk;

pub use path_glob::{InvalidPathFilter, PathFilter, PathGlob};
pub use sibling_worktree::{in_sibling_worktree, is_sibling_worktree};
pub use targets::{Target, TargetReport, discover_targets};
pub use topology::{
    GitTopology, Manifest, ManifestKind, Submodule, WorkspaceTopology, WorktreeKind,
    discover_topology,
};

#[cfg(unix)]
pub use files::read_workspace_symlink;
pub use files::{
    EntryPresence, PathPresence, entry_presence, names_nothing, open_lock_file, open_regular_file,
    open_regular_path_no_follow, path_presence, stamps, stat_regular_file,
};
pub use lsp_config::{
    LspSettingsError, WorkspaceLspConfig, load_lsp_config, load_lsp_settings, load_semantic_tools,
    parse_lsp_settings,
};
pub use manifests::{ManifestDiscovery, discover_manifests};
pub use registry::{
    MAX_REGISTERED_REPOS, MAX_REGISTRY_FILE_BYTES, REGISTRY_SCHEMA_VERSION, RegisteredRepo,
    RegistryError, RepoId, RepoKind, RepoRegistry,
};
pub use walk::{SkipCounts, WalkLimits, WalkOutcome, WalkedFile, walk, walk_pruned, walk_until};

use rhumbly_core::{CoreError, Revision};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use thiserror::Error;

/// How a workspace was discovered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceKind {
    /// A Git worktree.
    Git {
        /// Whether Git stores this worktree's private metadata separately.
        is_linked_worktree: bool,
    },
    /// A directory outside a Git worktree.
    Plain,
}

/// The root and Git identity of a workspace.
#[derive(Debug)]
pub struct Workspace {
    /// Canonical worktree or plain-directory path.
    pub root: PathBuf,
    /// Canonical, per-worktree Git metadata directory.
    pub git_dir: Option<PathBuf>,
    /// The HEAD commit, if resolvable.
    pub revision: Option<Revision>,
    /// The type of workspace.
    pub kind: WorkspaceKind,
}

impl Workspace {
    /// Returns the private index directory for this workspace.
    pub fn index_dir(&self) -> PathBuf {
        match &self.git_dir {
            Some(git_dir) => git_dir.join("rhumbly"),
            None => self.root.join(".rhumbly"),
        }
    }
}

/// Workspace discovery or enumeration failed.
#[derive(Debug, Error)]
pub enum WorkspaceError {
    /// An input path could not be accessed.
    #[error("could not access {:?}", rhumbly_core::simplified(path))]
    Io {
        /// The path being accessed.
        path: PathBuf,
        /// The filesystem error.
        #[source]
        source: io::Error,
    },
    /// The start path is not a directory.
    #[error("workspace path {:?} is not a directory", rhumbly_core::simplified(.0))]
    NotDirectory(PathBuf),
    /// Git discovery encountered an error.
    #[error(
        "could not discover Git workspace at {:?}",
        rhumbly_core::simplified(path)
    )]
    Git {
        /// The discovery start path.
        path: PathBuf,
        /// Git discovery details.
        #[source]
        source: gix::Error,
    },
    /// Git metadata points outside a supported workspace layout.
    #[error("untrusted Git repository layout at {:?}", rhumbly_core::simplified(.0))]
    UntrustedRepositoryLayout(PathBuf),
    /// Git provided an invalid revision.
    #[error("invalid workspace revision")]
    Revision(#[from] CoreError),
    /// The walker could not process a path or ignore rule.
    #[error("workspace walk failed")]
    Walk(#[from] ignore::Error),
    /// The workspace contains more eligible files than allowed.
    #[error("workspace exceeds the maximum of {0} files")]
    TooManyFiles(usize),
}

impl WorkspaceError {
    fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}

/// Discovers a Git worktree from a directory or treats it as a plain workspace.
pub fn discover(start: &Path) -> Result<Workspace, WorkspaceError> {
    discover_worktree(start, false)
}

fn discover_worktree(start: &Path, isolated: bool) -> Result<Workspace, WorkspaceError> {
    let start = canonicalize(start)?;
    if !fs::metadata(&start)
        .map_err(|source| WorkspaceError::io(&start, source))?
        .is_dir()
    {
        return Err(WorkspaceError::NotDirectory(start));
    }
    let opened = if isolated {
        reject_git_symlink(&start)?;
        gix::ThreadSafeRepository::discover_opts(&start, Default::default(), |_, _| {
            gix::open::Options::isolated()
        })
        .map(|repo| repo.to_thread_local())
    } else {
        gix::discover(&start)
    };
    let repository = match opened {
        Ok(repository) => repository,
        Err(error)
            if error.is_not_found()
                && !start
                    .ancestors()
                    .any(|dir| fs::symlink_metadata(dir.join(".git")).is_ok()) =>
        {
            return Ok(plain(start));
        }
        Err(source) => {
            return Err(WorkspaceError::Git {
                path: start,
                source,
            });
        }
    };
    git_workspace(&start, &repository)
}

fn reject_git_symlink(start: &Path) -> Result<(), WorkspaceError> {
    for dir in start.ancestors() {
        let marker = dir.join(".git");
        match marker.symlink_metadata() {
            Ok(metadata) if metadata.is_symlink() => {
                return Err(WorkspaceError::UntrustedRepositoryLayout(dir.to_owned()));
            }
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(WorkspaceError::io(&marker, error)),
        }
    }
    Ok(())
}

fn git_workspace(start: &Path, repository: &gix::Repository) -> Result<Workspace, WorkspaceError> {
    let untrusted = || WorkspaceError::UntrustedRepositoryLayout(start.to_owned());
    if repository
        .config_snapshot()
        .plumbing()
        .raw_value("core.worktree")
        .is_ok()
    {
        return Err(untrusted());
    }
    let root = canonicalize(repository.workdir().ok_or_else(untrusted)?)?;
    let git_dir = canonicalize(repository.git_dir())?;
    let is_linked_worktree = repository.kind() == gix::repository::Kind::LinkedWorkTree;
    if !start.starts_with(&root) || !valid_git_dir(repository, &root, &git_dir, is_linked_worktree)?
    {
        return Err(untrusted());
    }
    Ok(Workspace {
        root,
        git_dir: Some(git_dir),
        revision: head_revision(repository, start)?,
        kind: WorkspaceKind::Git { is_linked_worktree },
    })
}

fn valid_git_dir(
    repository: &gix::Repository,
    root: &Path,
    git_dir: &Path,
    linked: bool,
) -> Result<bool, WorkspaceError> {
    let dot_git = root.join(".git");
    let common = canonicalize(repository.common_dir())?;
    if !linked {
        return Ok(git_dir == dot_git && common == git_dir);
    }
    let backlink = git_dir.join("gitdir");
    if common.file_name().is_none_or(|name| name != ".git")
        || git_dir.parent() != Some(common.join("worktrees").as_path())
        || !fs::symlink_metadata(&dot_git).is_ok_and(|metadata| metadata.is_file())
        || !fs::symlink_metadata(&backlink).is_ok_and(|metadata| metadata.is_file())
    {
        return Ok(false);
    }
    Ok(
        gix::discover::path::from_plain_file_relative_to_file(&backlink)
            .and_then(Result::ok)
            .and_then(|path| path.canonicalize().ok())
            .is_some_and(|target| target == dot_git),
    )
}

fn head_revision(
    repository: &gix::Repository,
    start: &Path,
) -> Result<Option<Revision>, WorkspaceError> {
    let git_error = |source| WorkspaceError::Git {
        path: start.to_owned(),
        source,
    };
    let mut head = repository.head().map_err(git_error)?;
    if head.is_unborn() {
        return Ok(None);
    }
    let commit = head.peel_to_commit().map_err(git_error)?;
    Ok(Some(Revision::new(commit.id.to_string())?))
}

fn canonicalize(path: &Path) -> Result<PathBuf, WorkspaceError> {
    fs::canonicalize(path).map_err(|source| WorkspaceError::io(path, source))
}

fn plain(root: PathBuf) -> Workspace {
    Workspace {
        root,
        git_dir: None,
        revision: None,
        kind: WorkspaceKind::Plain,
    }
}
