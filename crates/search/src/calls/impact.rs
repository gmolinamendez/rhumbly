use super::{
    CallLimits, CallQuery, CallReport, CallRequest, CallResults, callers, source::Grounder,
    state::State,
};
use crate::{
    BudgetFormat, MAX_BUDGET_BYTES, SearchError,
    deadline::Deadline,
    symbols::{SymbolHit, SymbolProvenance},
};
use rhumbly_core::{Certainty, Language};
use rhumbly_store::{CallDefinition, CallSnapshot, StoreError};
use rhumbly_workspace::{WalkedFile, Workspace};

/// Run the existing callers traversal with grounded exact roots supplied by impact.
pub(crate) fn impact_callers(
    workspace: &Workspace,
    snapshot: &CallSnapshot<'_>,
    roots: &[CallDefinition],
    depth: usize,
    deadline: Deadline,
    files: &[WalkedFile],
    overlay: &crate::impact::overlay::Overlay,
) -> Result<Result<CallReport, SearchError>, StoreError> {
    let request = CallRequest {
        query: String::new(),
        operation: CallQuery::Callers { depth },
        language: None,
        ignore_case: false,
        limit: crate::MAX_LIMIT,
        budget_bytes: MAX_BUDGET_BYTES,
        format: BudgetFormat::Json,
        all_candidates: true,
        snippet: false,
        strict: false,
        timeout: deadline.remaining(),
        limits: CallLimits {
            omitted_cap: 1,
            ..CallLimits::default()
        },
    };
    let ground = Grounder::new(
        &workspace.root,
        &overlay.files,
        snapshot.generation.revision.as_ref(),
    );
    let mut state = State::new(&request, snapshot, ground, deadline);
    state.worktree_scope = Some(files);
    state.overlay = Some(overlay);
    let root_count = roots.len();
    let roots: Vec<_> = roots
        .iter()
        .filter_map(|row| {
            let hit = if row.extraction_id < 0 {
                historical(row)
            } else {
                state.ground.definition(row)
            }?;
            Some((row.clone(), hit))
        })
        .collect();
    if roots.len() < root_count {
        state.reasons.insert("unavailable_call_roots");
    }
    let results = CallResults::Callers(callers::traverse(&mut state, &roots, depth)?);
    Ok(state.finish(
        roots,
        results,
        super::state::missing(snapshot, &request),
        workspace.index_dir(),
    ))
}

fn historical(row: &CallDefinition) -> Option<SymbolHit> {
    let symbol = &row.symbol;
    let qualified_name = match &symbol.container {
        Some(container) => format!("{container}.{}", symbol.name),
        None => symbol.name.clone(),
    };
    Some(SymbolHit {
        path: symbol.path.clone(),
        kind: symbol.kind,
        name: symbol.name.clone(),
        qualified_name,
        language: symbol.language.parse::<Language>().ok()?,
        line: 0,
        column: 0,
        byte_range: symbol.range?,
        name_range: symbol.name_range?,
        snippet: None,
        source: None,
        signature: String::new(),
        provenance: SymbolProvenance {
            revision: None,
            file_hash: symbol.file_hash,
            extractor: symbol.extractor.clone(),
            certainty: Certainty::Explicit,
        },
    })
}
