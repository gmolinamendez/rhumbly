use crate::UiError;
use rhumbly_core::Freshness;
use rhumbly_index::{PublishedState, StatusReport, read_published_calls, status};
use rhumbly_store::{CallSnapshot, LanguageCoverage, StoreError};
use serde::Serialize;
use std::{collections::BTreeMap, path::Path, time::Duration};

/// Health and coverage summary returned by `/api/health`.
#[derive(Debug, Serialize)]
pub struct HealthView {
    /// Versioned response schema.
    pub schema: &'static str,
    /// Availability state (`ok`, `unavailable`, or `root_mismatch`).
    pub status: &'static str,
    /// Pinned SQLite generation identifier.
    pub generation: Option<i64>,
    /// Pinned Git revision.
    pub revision: Option<String>,
    /// Current workspace freshness against the pinned generation.
    pub freshness: Freshness,
    /// Optional unavailability reason (e.g. `root_mismatch`).
    pub reason: Option<String>,
    /// Aggregate entity counts.
    pub counts: HealthCounts,
    /// Per-language extraction coverage.
    pub coverage: BTreeMap<String, LanguageCoverageDto>,
}

/// Summary counters for `/api/health`.
#[derive(Debug, Default, Serialize)]
pub struct HealthCounts {
    /// Indexed files in the published generation.
    pub files: u64,
    /// Indexed symbol definitions.
    pub symbols: u64,
    /// Indexed call/macro reference sites.
    pub references: u64,
    /// Files with complete or partial structural extraction.
    pub extracted_files: usize,
    /// Files with partial structural extraction.
    pub partial_files: usize,
    /// Files whose extraction failed.
    pub failed_files: usize,
    /// Supported-language files lacking extraction rows.
    pub missing_files: usize,
}

/// Per-language extraction counts.
#[derive(Debug, Serialize)]
pub struct LanguageCoverageDto {
    /// Total files for this language.
    pub files: usize,
    /// Extracted files (`ok` or `partial`).
    pub extracted: usize,
    /// Partial extractions.
    pub partial: usize,
    /// Failed extractions.
    pub failed: usize,
    /// Missing extractions.
    pub missing: usize,
}

/// Reads `/api/health` over the pinned published generation.
pub fn load_health(workspace_root: &Path, timeout: Duration) -> Result<HealthView, UiError> {
    let status_report = status(workspace_root)?;
    let state = read_published_calls(workspace_root, timeout, |_, snapshot| {
        build_health_from_snapshot(snapshot, &status_report)
    })?;
    match state {
        PublishedState::Unavailable(_) => Ok(unavailable_health("unavailable", None)),
        PublishedState::RootMismatch { .. } => {
            Ok(unavailable_health("root_mismatch", Some("root_mismatch")))
        }
        PublishedState::Available { snapshot, .. } => Ok(snapshot),
    }
}

fn build_health_from_snapshot(
    snapshot: &CallSnapshot<'_>,
    status_report: &StatusReport,
) -> Result<HealthView, StoreError> {
    let (symbols, references) = snapshot.extraction_totals()?;
    let mut counts = HealthCounts {
        files: snapshot.generation.file_count,
        symbols,
        references,
        ..HealthCounts::default()
    };
    let mut coverage = BTreeMap::new();
    for (lang, cov) in &snapshot.coverage {
        let missing = cov.missing();
        counts.extracted_files += cov.extracted;
        counts.partial_files += cov.partial;
        counts.failed_files += cov.failed;
        counts.missing_files += missing;
        coverage.insert(
            lang.as_str().to_owned(),
            LanguageCoverageDto {
                files: cov.files,
                extracted: cov.extracted,
                partial: cov.partial,
                failed: cov.failed,
                missing,
            },
        );
    }
    Ok(HealthView {
        schema: "rhumbly.ui.health.v1",
        status: "ok",
        generation: Some(snapshot.generation.id),
        revision: snapshot
            .generation
            .revision
            .as_ref()
            .map(|r| r.as_str().to_owned()),
        freshness: snapshot_freshness(snapshot, status_report),
        reason: None,
        counts,
        coverage,
    })
}

fn unavailable_health(status_label: &'static str, reason: Option<&str>) -> HealthView {
    HealthView {
        schema: "rhumbly.ui.health.v1",
        status: status_label,
        generation: None,
        revision: None,
        freshness: Freshness::Unavailable,
        reason: reason.map(str::to_owned),
        counts: HealthCounts::default(),
        coverage: BTreeMap::new(),
    }
}

pub(super) fn snapshot_freshness(
    snapshot: &CallSnapshot<'_>,
    status_report: &StatusReport,
) -> Freshness {
    if status_report.freshness == Freshness::Stale
        || status_report.generation != Some(snapshot.generation.id)
    {
        return Freshness::Stale;
    }
    let has_gaps = snapshot
        .coverage
        .values()
        .any(|c: &LanguageCoverage| c.partial > 0 || c.failed > 0 || c.missing() > 0);
    if has_gaps {
        Freshness::Partial
    } else {
        Freshness::Fresh
    }
}
