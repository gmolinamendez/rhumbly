use super::{
    BeforeAfterExtraction, ChangedFile, ExtractionSnapshot, FileChangeKind, InvalidationError,
    InvalidationLimits, InvalidationPlan, SymbolSurface, build_graph_from_snapshot,
    classify_changes, plan_invalidation,
};
use rhumbly_core::{ExtractionStatus, RelativePath, language_for_path};
use rhumbly_store::{
    ExtractionState, FileSymbolFact, GenerationId, InvalidationSnapshot, InvalidationSnapshotState,
    Store,
};
use std::{collections::BTreeMap, time::Duration};

const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(30);

/// Plans incremental invalidation directly from a pinned published generation in `store`.
pub fn plan_from_store(
    store: &mut Store,
    generation: GenerationId,
    changed_files: &[ChangedFile],
    before_after_extractions: &BTreeMap<RelativePath, BeforeAfterExtraction>,
    limits: &InvalidationLimits,
) -> Result<InvalidationPlan, InvalidationError> {
    let extractors = crate::current_extractor_ids();
    let max_facts = limits.max_edges.max(limits.max_files).saturating_mul(2);
    let snapshot = match store.invalidation_snapshot(
        generation,
        &extractors,
        limits.max_files,
        max_facts,
        SNAPSHOT_TIMEOUT,
    )? {
        InvalidationSnapshotState::NotPublished => return Err(InvalidationError::NotIndexed),
        InvalidationSnapshotState::GenerationMismatch { expected, actual } => {
            return Err(InvalidationError::GenerationMismatch { expected, actual });
        }
        InvalidationSnapshotState::Available(snapshot) => snapshot,
    };
    let graph = build_graph_from_snapshot(&snapshot, limits);
    let resolved = resolve_before_after(&snapshot, changed_files, before_after_extractions);
    let classified = classify_changes(changed_files, &resolved)?;
    Ok(plan_invalidation(&classified, &graph, limits))
}

fn resolve_before_after(
    snapshot: &InvalidationSnapshot,
    changed_files: &[ChangedFile],
    provided: &BTreeMap<RelativePath, BeforeAfterExtraction>,
) -> BTreeMap<RelativePath, BeforeAfterExtraction> {
    debug_assert!(
        snapshot
            .extraction_states
            .windows(2)
            .all(|w| w[0].path <= w[1].path)
    );
    debug_assert!(snapshot.symbols.windows(2).all(|w| w[0].path <= w[1].path));
    let mut resolved = provided.clone();
    for change in changed_files {
        if change.kind != FileChangeKind::Modified || language_for_path(&change.path).is_none() {
            continue;
        }
        let has_before = resolved
            .get(&change.path)
            .is_some_and(|pair| pair.before.is_some());
        if has_before {
            continue;
        }
        if let Some(before) = stored_before_snapshot(snapshot, &change.path) {
            let entry = resolved.entry(change.path.clone()).or_default();
            entry.before = Some(before);
        }
    }
    resolved
}

fn stored_before_snapshot(
    snapshot: &InvalidationSnapshot,
    path: &RelativePath,
) -> Option<ExtractionSnapshot> {
    let state_idx = snapshot
        .extraction_states
        .partition_point(|entry| entry.path < *path);
    let state = snapshot
        .extraction_states
        .get(state_idx)
        .filter(|entry| entry.path == *path)?
        .state;
    let status = match state {
        ExtractionState::Ok => ExtractionStatus::Ok,
        ExtractionState::Partial => ExtractionStatus::Partial,
        ExtractionState::Failed => return None,
    };
    let start = snapshot.symbols.partition_point(|sym| sym.path < *path);
    let end = start + snapshot.symbols[start..].partition_point(|sym| sym.path == *path);
    let symbols = snapshot.symbols[start..end]
        .iter()
        .map(surface_from_fact)
        .collect();
    Some(ExtractionSnapshot::from_surfaces(status, symbols))
}

fn surface_from_fact(fact: &FileSymbolFact) -> SymbolSurface {
    let mut bases = fact.bases.clone();
    bases.sort();
    SymbolSurface {
        kind: fact.kind,
        name: fact.name.clone(),
        container: fact.container.clone(),
        bases,
        extension_receiver: fact.extension_receiver.clone(),
        value_type: fact.value_type.clone(),
        param_min: fact.param_min.map(u32::from),
        param_max: fact.param_max.map(u32::from),
        type_arity: fact.type_arity.map(u32::from),
    }
}
