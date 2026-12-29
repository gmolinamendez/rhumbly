use super::{
    Cache, CorpusOptions, Repository,
    cache::create_private_directory,
    git::{Git, LOCAL_TIMEOUT},
};
use crate::EvalError;
use serde::Serialize;
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    time::Duration,
};

/// Outcome of fetching one corpus repository.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FetchStatus {
    Fetched,
    Cached,
    Failed,
}

impl FetchStatus {
    /// Stable record status.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fetched => "fetched",
            Self::Cached => "cached",
            Self::Failed => "failed",
        }
    }
}

/// Result for one selected corpus repository.
#[derive(Serialize)]
pub struct FetchRecord {
    pub id: String,
    pub status: FetchStatus,
    #[serde(serialize_with = "rhumbly_core::serialize_simplified")]
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Fetch pinned HTTPS repositories after explicit network opt-in.
pub fn fetch(
    root: &Path,
    options: &CorpusOptions,
    allow_network: bool,
) -> Result<Vec<FetchRecord>, EvalError> {
    if !allow_network {
        return Err(EvalError::NetworkRequired);
    }
    let repos = options.select(root)?;
    let git = Git::discover()?;
    let cache = Cache::open(options.cache.as_deref())?;
    Ok(repos
        .iter()
        .map(|repo| {
            let path = cache.repository_path(repo);
            let result = cache
                .repository(repo)
                .and_then(|path| fetch_one(&git, repo, &path));
            let (status, reason) = match result {
                Ok(status) => (status, None),
                Err(error) => (FetchStatus::Failed, Some(error.to_string())),
            };
            FetchRecord {
                id: repo.id.clone(),
                status,
                path,
                reason,
            }
        })
        .collect())
}

pub(super) fn fetch_one(
    git: &Git,
    repo: &Repository,
    path: &Path,
) -> Result<FetchStatus, EvalError> {
    match create_private_directory(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            git.verify_checkout(path, &repo.sha)?;
            return Ok(FetchStatus::Cached);
        }
        Err(error) => return Err(error.into()),
    }
    git.run(
        None,
        [
            OsStr::new("init"),
            OsStr::new("--quiet"),
            OsStr::new("--object-format=sha1"),
            path.as_os_str(),
        ],
        "init",
        LOCAL_TIMEOUT,
    )?;
    git.run(
        Some(path),
        [
            "-c",
            "transfer.fsckObjects=true",
            "fetch",
            "--depth",
            "1",
            "--no-tags",
            "--quiet",
            &repo.url,
            &repo.sha,
        ],
        "fetch",
        Duration::from_secs(600),
    )?;
    git.run(
        Some(path),
        ["checkout", "--quiet", "--detach", "FETCH_HEAD"],
        "checkout",
        LOCAL_TIMEOUT,
    )?;
    git.verify_checkout(path, &repo.sha)?;
    Ok(FetchStatus::Fetched)
}
