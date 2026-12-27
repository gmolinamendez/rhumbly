use super::*;
use crate::{
    BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_TIMEOUT,
    calls::{CallLimits, CallQuery, CallRequest, source::Grounder, state::LOOKUP_BYTES},
    deadline::Deadline,
    symbols::query::QualifiedQuery,
};
use rhumbly_core::Certainty;
use rhumbly_index::{WalkLimits, index, read_published_calls};

#[test]
fn arity_only_lookup_at_memory_cap_keeps_the_name_link() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    std::fs::write(
        directory.path().join("fixture.php"),
        "<?php function target($required) {} function run() { target(); }",
    )?;
    index(directory.path(), &WalkLimits::default())?;
    let request = CallRequest {
        query: "target".to_owned(),
        operation: CallQuery::Callers { depth: 1 },
        language: Some(Language::Php),
        ignore_case: false,
        limit: 10,
        budget_bytes: DEFAULT_BUDGET_BYTES,
        format: BudgetFormat::Json,
        all_candidates: true,
        snippet: false,
        strict: false,
        timeout: DEFAULT_TIMEOUT,
        limits: CallLimits::default(),
    };
    let query = QualifiedQuery::parse(&request.query)?;
    let published =
        read_published_calls(directory.path(), request.timeout, |workspace, snapshot| {
            for exhausted in [false, true] {
                let ground = Grounder::new(&workspace.root, &snapshot.files, None);
                let mut state =
                    State::new(&request, snapshot, ground, Deadline::after(request.timeout));
                let roots = state.roots(&query)?;
                if exhausted {
                    assert!(state.charge_lookup(LOOKUP_BYTES));
                }
                let caller_groups = traverse(&mut state, &roots, 1)?;
                assert_eq!(state.reasons.contains("lookup_memory_cap"), exhausted);
                let links: Vec<_> = caller_groups
                    .iter()
                    .flat_map(|group| &group.links)
                    .collect();
                assert_eq!(links.len(), usize::from(exhausted));
                if let Some(link) = links.first() {
                    assert_eq!(link.target.certainty, Certainty::Candidate);
                    assert_eq!(link.target.resolution, "name_match");
                }
            }
            Ok(())
        })?;
    assert!(matches!(
        published,
        rhumbly_index::PublishedState::Available { .. }
    ));
    Ok(())
}
