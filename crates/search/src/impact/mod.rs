//! Source-grounded working-tree impact for FR-09.

mod affected;
mod changed;
mod contracts;
mod dependents;
mod markers;
pub(crate) mod overlay;
mod recommendation;
mod report;
mod symbols;

pub use affected::{AffectedTest, AffectedTests, Recommendation, affected_tests};
pub use contracts::{AffectedContract, ContractChange};
pub use markers::test_path;
pub use recommendation::{TestRecommendation, TestScope};
pub use report::*;

use crate::{SearchError, deadline::Deadline, validate_bounds};
use rhumbly_core::Freshness;
use rhumbly_index::{IndexError, PublishedState, read_published_calls};
use rhumbly_store::{CallSnapshot, StoreError};
use rhumbly_workspace::{
    WalkLimits, Workspace, WorkspaceError, discover,
    git::{BaseTree, GitReadError},
};
use std::{path::Path, time::Duration};
use thiserror::Error;

/// Parameters shared by CLI and MCP impact requests.
pub struct ImpactRequest {
    pub base: String,
    pub depth: usize,
    pub limit: usize,
    pub budget_bytes: usize,
    pub strict: bool,
    pub timeout: Duration,
}

/// Impact could not return a valid report.
#[derive(Debug, Error)]
pub enum ImpactError {
    #[error(transparent)]
    Git(#[from] GitReadError),
    #[error(transparent)]
    Workspace(#[from] WorkspaceError),
    #[error(transparent)]
    Index(#[from] IndexError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Query(#[from] SearchError),
    #[error("impact requires a fresh published index in strict mode")]
    StaleIndex,
    #[error("impact byte budget of {0} cannot fit the required report metadata")]
    BudgetTooSmall(usize),
    #[error("could not serialize impact evidence")]
    Serialization(#[from] serde_json::Error),
    #[error("affected test {0} does not match a dependent")]
    DanglingTest(usize),
}

/// Compares a pinned Git base with the working tree and reads one published caller snapshot.
pub fn impact(start: &Path, request: &ImpactRequest) -> Result<ImpactReport, ImpactError> {
    validate_bounds(request.limit, request.budget_bytes)?;
    if !(1..=3).contains(&request.depth) {
        return Err(SearchError::InvalidCallDepth.into());
    }
    let deadline = Deadline::after(request.timeout);
    let workspace = discover(start)?;
    let base = BaseTree::resolve(&workspace, &request.base)?;
    let result = read_published_calls(&workspace.root, deadline.remaining(), |_, snapshot| {
        Ok(run(&workspace, &base, request, deadline, Some(snapshot)))
    });
    match result {
        Ok(PublishedState::Available { snapshot, .. }) => snapshot,
        Ok(PublishedState::Unavailable(_) | PublishedState::RootMismatch { .. }) => {
            run(&workspace, &base, request, deadline, None)
        }
        Err(IndexError::Store(StoreError::Interrupted)) if !request.strict => {
            let mut report = ImpactReport::new(base.revision, request.budget_bytes)?;
            report.truncate("query_timeout");
            report.note("stale_index");
            report.note("no_test_markers_found");
            report.finish()
        }
        Err(error) => Err(error.into()),
    }
}

fn run(
    workspace: &Workspace,
    base: &BaseTree,
    request: &ImpactRequest,
    deadline: Deadline,
    snapshot: Option<&CallSnapshot<'_>>,
) -> Result<ImpactReport, ImpactError> {
    let mut report = ImpactReport::new(base.revision.clone(), request.budget_bytes)?;
    note_index_state(&mut report, snapshot);
    let limits = WalkLimits::default();
    let mut comparison = changed::Comparison::new(
        workspace,
        base,
        request,
        deadline,
        snapshot,
        &mut report,
        limits,
    )?;
    let (roots, files) = comparison.collect()?;
    if let Some(reason) = report.unchanged_reason().filter(|_| !deadline.expired()) {
        report.note(reason);
    } else {
        dependents::collect(
            workspace,
            snapshot,
            request,
            deadline,
            &files,
            roots,
            &mut report,
        )?;
        if deadline.expired() {
            report.truncate("query_timeout");
        }
    }
    if request.strict && report.freshness != Freshness::Fresh {
        return Err(ImpactError::StaleIndex);
    }
    report.finish()
}

fn note_index_state(report: &mut ImpactReport, snapshot: Option<&CallSnapshot<'_>>) {
    if let Some(snapshot) = snapshot {
        report.generation = Some(snapshot.generation.id.to_string());
        report.freshness = Freshness::Fresh;
        if snapshot
            .coverage
            .values()
            .any(|counts| counts.partial + counts.failed + counts.missing() > 0)
        {
            report.freshness = Freshness::Partial;
            report.truncate("partial_index_coverage");
        }
    } else {
        report.note("stale_index");
    }
}
