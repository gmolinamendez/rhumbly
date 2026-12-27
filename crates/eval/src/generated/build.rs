use super::{derive, files, tool::Indexer, worktree::Worktree};
use crate::{
    CorpusOptions, EvalError,
    corpus::{
        Cache, Repository,
        cache::{directory_exists, regular_or_missing},
        git::Git,
    },
    process::restricted_path,
    scip::{MAX_INPUT, ScipError},
};
use serde::Serialize;
use std::{
    ffi::OsString,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

/// Trust, network and sampling options for a development truth build.
pub struct TruthOptions {
    pub corpus: CorpusOptions,
    pub allow_network: bool,
    pub trust_tool: bool,
    pub per_repo: usize,
    pub seed: u64,
}

/// Outcome of one independent truth build.
#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TruthStatus {
    Built,
    /// The repository is not fetched and was not explicitly selected.
    Skipped,
    /// No trusted indexer is installed or configured for the repository language.
    Unavailable,
    Failed,
}

impl TruthStatus {
    /// Stable record status.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Built => "built",
            Self::Skipped => "skipped",
            Self::Unavailable => "unavailable",
            Self::Failed => "failed",
        }
    }
}

/// Result for one selected independent truth build.
#[derive(Serialize)]
pub struct TruthRecord {
    pub id: String,
    pub status: TruthStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queries: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl TruthRecord {
    fn new(repo: &Repository, status: TruthStatus, reason: Option<String>) -> Self {
        Self {
            id: repo.id.clone(),
            status,
            tool: None,
            queries: None,
            reason,
        }
    }
}

/// Builds development queries from trusted independent tools with network opt-in.
pub fn build_truth(root: &Path, options: &TruthOptions) -> Result<Vec<TruthRecord>, EvalError> {
    if !options.allow_network {
        return Err(EvalError::NetworkRequired);
    }
    if !options.trust_tool {
        return Err(EvalError::TrustRequired);
    }
    if !(1..=200).contains(&options.per_repo) {
        return Err(EvalError::Invalid(
            "--per-repo must be between 1 and 200".into(),
        ));
    }
    let builder = Builder {
        root,
        options,
        git: Git::discover()?,
        cache: Cache::open(options.corpus.cache.as_deref())?,
        path: restricted_path(&std::env::var_os("PATH").unwrap_or_default())?,
    };
    let records: Vec<_> = options
        .corpus
        .select(root)?
        .iter()
        .map(|repo| builder.record(repo, |name| std::env::var_os(name)))
        .collect();
    if records
        .iter()
        .all(|record| record.status == TruthStatus::Skipped)
    {
        return Err(EvalError::Invalid(
            "no selected repository is fetched; run `eval corpus fetch` first".into(),
        ));
    }
    Ok(records)
}

struct Builder<'a> {
    root: &'a Path,
    options: &'a TruthOptions,
    git: Git,
    cache: Cache,
    path: OsString,
}

impl Builder<'_> {
    fn record(&self, repo: &Repository, lookup: impl Fn(&str) -> Option<OsString>) -> TruthRecord {
        let tool =
            match Indexer::discover(repo, &self.path, &[self.cache.root(), self.root], lookup) {
                Ok(tool) => tool,
                Err(reason) => {
                    return TruthRecord::new(
                        repo,
                        TruthStatus::Unavailable,
                        Some(reason.to_string()),
                    );
                }
            };
        let checkout = match self.fetched_checkout(repo) {
            Ok(Some(checkout)) => checkout,
            Ok(None) => {
                let status = if self.options.corpus.repos.is_empty() {
                    TruthStatus::Skipped
                } else {
                    TruthStatus::Failed
                };
                return TruthRecord::new(repo, status, Some("not fetched".into()));
            }
            Err(error) => {
                return TruthRecord::new(repo, TruthStatus::Failed, Some(error.to_string()));
            }
        };
        let mut record = TruthRecord::new(repo, TruthStatus::Failed, None);
        record.tool = Some(tool.name);
        match self.build_one(repo, &checkout, &tool) {
            Ok(queries) => {
                record.status = TruthStatus::Built;
                record.queries = Some(queries);
            }
            Err(error) => record.reason = Some(error.to_string()),
        }
        record
    }

    fn fetched_checkout(&self, repo: &Repository) -> Result<Option<PathBuf>, EvalError> {
        let checkout = self.cache.repository(repo)?;
        if !directory_exists(&checkout)? {
            return Ok(None);
        }
        self.git.verify_checkout(&checkout, &repo.sha)?;
        Ok(Some(checkout))
    }

    fn build_one(
        &self,
        repo: &Repository,
        checkout: &Path,
        tool: &Indexer,
    ) -> Result<usize, EvalError> {
        let worktree = Worktree::prepare(&self.git, &self.cache, repo, checkout)?;
        let scip = self
            .cache
            .file("scip", &format!("{}-{}.scip", repo.id, &repo.sha[..12]))?;
        if regular_or_missing(&scip)? {
            fs::remove_file(&scip)?;
        }
        let (version, setup) = worktree.use_detached(&repo.sha, || {
            tool.index(&self.cache, repo, worktree.path(), &scip)
        })?;
        self.git.verify_checkout(checkout, &repo.sha)?;
        let bytes = read_index(&scip)?;
        let (queries, mut metadata) = derive(
            repo,
            checkout,
            &bytes,
            tool.name,
            &version,
            self.options.seed,
            self.options.per_repo,
        )?;
        metadata.setup = setup;
        files::write(self.root, repo, &queries, &metadata)?;
        Ok(queries.len())
    }
}

fn read_index(path: &Path) -> Result<Vec<u8>, EvalError> {
    if !regular_or_missing(path)? {
        return Err(EvalError::Invalid(
            "indexer did not produce SCIP output".into(),
        ));
    }
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    if length > MAX_INPUT as u64 {
        return Err(ScipError::Limit("input").into());
    }
    let mut bytes = Vec::new();
    file.take((MAX_INPUT + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_INPUT {
        return Err(ScipError::Limit("input").into());
    }
    Ok(bytes)
}

#[cfg(all(test, unix))]
#[path = "build_tests.rs"]
mod tests;
