//! Read-only snapshot export over the published generation (FR-12).

mod records;
mod scope;

pub use records::ExportRecord;

use crate::{
    DEFAULT_TIMEOUT, MAX_LIMIT, MAX_TIMEOUT_SECS, SearchError, TruncationReason, deadline::Deadline,
};
use rhumbly_core::{Freshness, Revision, language_for_path};
use rhumbly_index::{IndexError, PublishedState, read_published_export};
use rhumbly_store::{CallSnapshot, GenerationId, StoreError};
use rhumbly_workspace::{
    Workspace, WorkspaceError,
    git::{BaseTree, GitReadError},
};
use serde::Serialize;
use std::{path::Path, time::Duration};
use thiserror::Error;

/// Bounds and revision selection for a snapshot export.
pub struct ExportRequest<'a> {
    pub revision: Option<&'a str>,
    pub limit: usize,
    pub timeout: Duration,
    pub strict: bool,
}

/// Why an export could not return a snapshot.
#[derive(Debug, Error)]
pub enum ExportError {
    #[error(transparent)]
    Search(#[from] SearchError),
    #[error("index operation failed")]
    Index(#[from] IndexError),
    #[error("workspace scope could not be checked")]
    Scope(#[from] WorkspaceError),
    #[error("requested revision could not be resolved")]
    Revision(#[from] GitReadError),
    #[error("requested revision is not the published revision")]
    RevisionUnavailable,
    #[error("index is stale; run `rhumbly index`")]
    Stale,
    #[error("index freshness could not be verified before the query timeout")]
    FreshnessTimeout,
    #[error("index freshness could not be verified for the whole workspace")]
    IncompleteScope,
    #[error("timeout must be greater than zero and at most {MAX_TIMEOUT_SECS} seconds")]
    TimeoutOutOfRange,
}

/// The entries and metadata collected from one pinned generation.
pub struct ExportReport {
    pub snapshot: ExportSnapshot,
    pub results: Vec<ExportRecord>,
    pub reason: Option<TruncationReason>,
}

/// Metadata shared by every fact in the export.
#[derive(Serialize)]
pub struct ExportSnapshot {
    pub generation: GenerationId,
    pub revision: Option<Revision>,
    pub freshness: Freshness,
    pub coverage: ExportCoverage,
}

/// Counts for the pinned generation before export filtering or truncation.
#[derive(Serialize)]
pub struct ExportCoverage {
    pub indexed_files: u64,
    pub supported_files: usize,
    pub extracted_files: usize,
    pub partial_extractions: usize,
    pub failed_extractions: usize,
}

/// Reads the current published generation and checks the worktree against it.
pub fn export(start: &Path, request: &ExportRequest<'_>) -> Result<ExportReport, ExportError> {
    if !(1..=MAX_LIMIT).contains(&request.limit) {
        return Err(SearchError::LimitOutOfRange.into());
    }
    if request.timeout.is_zero() || request.timeout > Duration::from_secs(MAX_TIMEOUT_SECS) {
        return Err(ExportError::TimeoutOutOfRange);
    }
    let deadline = Deadline::after(request.timeout);
    let state = read_published_export(start, deadline.remaining(), |workspace, snapshot| {
        collect(workspace, snapshot, request, deadline)
    });
    match state {
        Ok(PublishedState::Available { snapshot, .. }) => snapshot,
        Ok(PublishedState::Unavailable(_)) => Err(SearchError::NoPublishedIndex.into()),
        Ok(PublishedState::RootMismatch { index_dir, .. }) => {
            Err(SearchError::RootMismatch(index_dir).into())
        }
        Err(IndexError::Store(StoreError::Interrupted)) => Err(ExportError::FreshnessTimeout),
        Err(error) => Err(error.into()),
    }
}

/// Default export timeout, in milliseconds.
pub const DEFAULT_TIMEOUT_MS: u64 = DEFAULT_TIMEOUT.as_secs() * 1_000;

fn collect(
    workspace: &Workspace,
    source: &CallSnapshot<'_>,
    request: &ExportRequest<'_>,
    deadline: Deadline,
) -> Result<Result<ExportReport, ExportError>, StoreError> {
    let (scope, freshness) = match scope::check(workspace, source, request, deadline) {
        Ok(checked) => checked,
        Err(error) => return Ok(Err(error)),
    };
    let mut report = ExportReport {
        snapshot: ExportSnapshot {
            generation: source.generation.id,
            revision: source.generation.revision.clone(),
            freshness,
            coverage: coverage(source),
        },
        results: Vec::new(),
        reason: None,
    };
    if let Some(scope) = scope {
        match collect_records(source, &scope, &mut report, request.limit, deadline) {
            Ok(()) => {}
            Err(StoreError::Interrupted) => report.reason = Some(TruncationReason::QueryTimeout),
            Err(error) => return Err(error),
        }
    } else {
        report.reason = Some(TruncationReason::QueryTimeout);
    }
    Ok(Ok(report))
}

fn collect_records(
    source: &CallSnapshot<'_>,
    scope: &scope::Scope<'_>,
    report: &mut ExportReport,
    limit: usize,
    deadline: Deadline,
) -> Result<(), StoreError> {
    for (file_index, file) in source.files.iter().enumerate() {
        if deadline.expired() {
            report.reason = Some(TruncationReason::QueryTimeout);
            break;
        }
        if !scope.includes(&file.path) {
            continue;
        }
        let language = language_for_path(&file.path);
        if !report.push(ExportRecord::file(file, language), limit, deadline) {
            break;
        }
        if let Some((language, hash)) = language.zip(file.content_hash) {
            source.visit_export_facts(file_index, limit - report.results.len() + 1, |fact| {
                report.push(
                    ExportRecord::fact(&file.path, hash, language, fact),
                    limit,
                    deadline,
                )
            })?;
        }
        if report.reason.is_some() {
            break;
        }
    }
    Ok(())
}

impl ExportReport {
    fn push(&mut self, record: ExportRecord, limit: usize, deadline: Deadline) -> bool {
        self.reason = if deadline.expired() {
            Some(TruncationReason::QueryTimeout)
        } else if self.results.len() == limit {
            Some(TruncationReason::Limit)
        } else {
            self.results.push(record);
            return true;
        };
        false
    }
}

fn coverage(source: &CallSnapshot<'_>) -> ExportCoverage {
    let languages = source.coverage.values();
    ExportCoverage {
        indexed_files: source.generation.file_count,
        supported_files: languages.clone().map(|coverage| coverage.files).sum(),
        extracted_files: languages.clone().map(|coverage| coverage.extracted).sum(),
        partial_extractions: languages.clone().map(|coverage| coverage.partial).sum(),
        failed_extractions: languages.map(|coverage| coverage.failed).sum(),
    }
}
