mod evaluate;
mod validate;

use crate::{IndexError, PublishedState, current_extractor_ids, published::read_with};
use rhumbly_adapters::{ExtractLimits, LineRange};
use rhumbly_core::{Freshness, Language, RelativePath, Revision, language_for_path};
use rhumbly_store::GenerationId;
use rhumbly_workspace::{WalkLimits, discover};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};
use thiserror::Error;

/// Maximum number of paths accepted by a single `status --path` query.
pub const MAX_STATUS_PATHS: usize = 100;

/// Errors returned while validating or evaluating per-path status queries.
#[derive(Debug, Error)]
pub enum StatusPathsError {
    /// No paths were supplied.
    #[error("at least one path is required")]
    EmptyPaths,
    /// More than [`MAX_STATUS_PATHS`] paths were supplied.
    #[error("at most {MAX_STATUS_PATHS} paths may be requested, got {0}")]
    TooManyPaths(usize),
    /// A path or one of its ancestors is a symlink leaving the repository.
    #[error("path leaves the repository through a symlink: {0}")]
    SymlinkEscape(RelativePath),
    /// Underlying workspace or index failure.
    #[error(transparent)]
    Index(#[from] IndexError),
}

/// First-match-wins index and syntax extraction state for one requested file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatusState {
    NotIndexed,
    Deleted,
    Changed,
    NotExtracted,
    Partial,
    Complete,
    TextOnly,
}

/// Status of one repository-relative path against the pinned published generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStatus {
    pub path: RelativePath,
    pub state: FileStatusState,
    pub freshness: Freshness,
    pub language: Option<&'static str>,
    pub extractor: Option<String>,
    pub unparsed_lines: Vec<LineRange>,
    pub unparsed_truncated: bool,
    pub reason: Option<String>,
}

/// Result of inspecting 1 to 100 repository-relative paths.
#[derive(Debug)]
pub struct PathStatusReport {
    pub generation: Option<GenerationId>,
    pub revision: Option<Revision>,
    pub files: Vec<FileStatus>,
    /// Number of full workspace walks performed (0 or 1).
    pub workspace_walks: usize,
}

/// Evaluates index and syntax extraction status for `paths` using default limits.
pub fn status_paths(
    start: &Path,
    paths: &[RelativePath],
) -> Result<PathStatusReport, StatusPathsError> {
    status_paths_with_limits(
        start,
        paths,
        &WalkLimits::default(),
        &ExtractLimits::default(),
    )
}

/// Evaluates index and syntax extraction status for `paths` with explicit limits.
pub fn status_paths_with_limits(
    start: &Path,
    paths: &[RelativePath],
    walk_limits: &WalkLimits,
    extract_limits: &ExtractLimits,
) -> Result<PathStatusReport, StatusPathsError> {
    if paths.is_empty() {
        return Err(StatusPathsError::EmptyPaths);
    }
    if paths.len() > MAX_STATUS_PATHS {
        return Err(StatusPathsError::TooManyPaths(paths.len()));
    }
    let unique = dedup_paths(paths);
    let workspace = discover(start).map_err(IndexError::from)?;
    validate::reject_symlink_escapes(&workspace.root, &unique)?;

    let extractor_ids: BTreeMap<Language, &'static str> = Language::ALL
        .into_iter()
        .zip(current_extractor_ids())
        .collect();
    let state = read_with(start, |_, store| {
        store.published_path_records(&unique, &extractor_ids)
    })?;
    match state {
        PublishedState::Unavailable(workspace) | PublishedState::RootMismatch { workspace, .. } => {
            Ok(unindexed_report(workspace.revision, unique))
        }
        PublishedState::Available {
            workspace,
            snapshot,
        } => {
            let mut evaluator = evaluate::Evaluator::new(&workspace, walk_limits, extract_limits);
            let mut files = Vec::with_capacity(unique.len());
            for path in &unique {
                let status = match snapshot.records.get(path) {
                    Some(record) => evaluator.eval_indexed(record)?,
                    None => evaluator.eval_not_indexed(path)?,
                };
                files.push(status);
            }
            let workspace_walks = evaluator.walks();
            Ok(PathStatusReport {
                generation: Some(snapshot.generation.id),
                revision: workspace.revision,
                files,
                workspace_walks,
            })
        }
    }
}

fn dedup_paths(paths: &[RelativePath]) -> Vec<RelativePath> {
    let mut seen = HashSet::with_capacity(paths.len());
    let mut unique = Vec::with_capacity(paths.len());
    for path in paths {
        if seen.insert(path.clone()) {
            unique.push(path.clone());
        }
    }
    unique
}

fn unindexed_report(revision: Option<Revision>, paths: Vec<RelativePath>) -> PathStatusReport {
    let files = paths
        .into_iter()
        .map(|path| FileStatus {
            language: language_for_path(&path).map(Language::as_str),
            path,
            state: FileStatusState::NotIndexed,
            freshness: Freshness::Unavailable,
            extractor: None,
            unparsed_lines: Vec::new(),
            unparsed_truncated: false,
            reason: Some("no published index".to_owned()),
        })
        .collect();
    PathStatusReport {
        generation: None,
        revision,
        files,
        workspace_walks: 0,
    }
}
