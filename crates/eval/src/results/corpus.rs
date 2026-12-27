use super::{CorpusOptions, EvalError, Query, RunOptions, run_with};
use crate::{
    artifacts::write_json,
    corpus::{Cache, git::Git},
    generated,
    rhumbly::Scope,
    source::Checkout,
    truth::CallerTruth,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

struct Pinned {
    id: String,
    sha: String,
    checkout: PathBuf,
    queries: Vec<Query>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum RepoStatus {
    Scored,
    SkippedNoQueries,
    SkippedNoTruth,
}

/// One selected manifest repository in `corpus.json`.
#[derive(Serialize)]
struct RepoRecord {
    id: String,
    sha: String,
    status: RepoStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    meta: Option<Value>,
}

#[derive(Serialize)]
struct Provenance<'a> {
    schema: &'static str,
    repos: &'a [RepoRecord],
}

struct Loaded {
    git: Git,
    pinned: Vec<Pinned>,
    records: Vec<RepoRecord>,
}

/// Artifacts directory and diagnostics from a corpus run.
pub struct CorpusRun {
    /// Directory the run artifacts were written to.
    pub out: PathBuf,
    /// Selected repositories that were not scored, for the caller's stderr.
    pub notes: Vec<String>,
}

/// Evaluates generated development queries on verified pinned checkouts.
pub fn run_corpus(options: &RunOptions, corpus: &CorpusOptions) -> Result<CorpusRun, EvalError> {
    options.suite.ensure_development()?;
    let root = options.root.canonicalize()?;
    let Loaded {
        git,
        pinned,
        records,
    } = load(&root, corpus)?;
    let out = run_with(
        options,
        &root,
        CallerTruth::default(),
        Scope::Corpus,
        |run, mut ripgrep| {
            if let Some(runner) = ripgrep.as_mut() {
                runner.enable_corpus();
            }
            for repo in &pinned {
                git.verify_checkout(&repo.checkout, &repo.sha)?;
                run.evaluate_source(
                    &Checkout(&repo.checkout),
                    &repo.id,
                    repo.queries.iter(),
                    ripgrep.as_deref_mut(),
                )?;
            }
            write_json(
                &run.out.join("corpus.json"),
                &Provenance {
                    schema: "rhumbly.eval.corpus_run.v1",
                    repos: &records,
                },
            )
        },
    )?;
    let notes = skip_notes(&records);
    Ok(CorpusRun { out, notes })
}

fn skip_notes(records: &[RepoRecord]) -> Vec<String> {
    records
        .iter()
        .filter_map(|record| match record.status {
            RepoStatus::Scored => None,
            RepoStatus::SkippedNoQueries => Some(format!("skipping {} (no queries)", record.id)),
            RepoStatus::SkippedNoTruth => {
                Some(format!("skipping {} (no generated queries)", record.id))
            }
        })
        .collect()
}

fn load(root: &Path, options: &CorpusOptions) -> Result<Loaded, EvalError> {
    let repos = options.select(root)?;
    let git = Git::discover()?;
    let cache = Cache::open(options.cache.as_deref())?;
    let mut ids = BTreeSet::new();
    let mut pinned = Vec::new();
    let mut records = Vec::new();
    for repo in repos {
        let mut record = RepoRecord {
            id: repo.id.clone(),
            sha: repo.sha.clone(),
            status: RepoStatus::SkippedNoTruth,
            meta: None,
        };
        match generated::load(root, &repo, &mut ids)? {
            None => {}
            Some(loaded) if loaded.queries.is_empty() => {
                record.status = RepoStatus::SkippedNoQueries;
            }
            Some(loaded) => {
                let checkout = cache.repository(&repo)?;
                git.verify_checkout(&checkout, &repo.sha)?;
                record.status = RepoStatus::Scored;
                record.meta = Some(loaded.meta);
                pinned.push(Pinned {
                    id: repo.id,
                    sha: repo.sha,
                    checkout,
                    queries: loaded.queries,
                });
            }
        }
        records.push(record);
    }
    if pinned.is_empty() {
        return Err(EvalError::Invalid(
            "corpus suite has no generated queries".into(),
        ));
    }
    Ok(Loaded {
        git,
        pinned,
        records,
    })
}
