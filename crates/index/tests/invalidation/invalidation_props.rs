use proptest::prelude::*;
use rhumbly_core::{ExtractionStatus, RelativePath};
use rhumbly_index::{
    BeforeAfterExtraction, ChangeScope, ChangedFile, ExtractionSnapshot, FileChangeKind,
    InvalidationGraph, InvalidationLimits, InvalidationMode, InvalidationReason, classify_changes,
    plan_invalidation,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
enum OpKind {
    AddedBody,
    AddedSig,
    ModifiedBody,
    ModifiedSig,
    Deleted,
    Renamed,
    BuildInput,
}

fn node_path(idx: usize) -> RelativePath {
    RelativePath::new(format!("src/f_{idx}.rs")).expect("valid path")
}

fn build_path(idx: usize) -> RelativePath {
    RelativePath::new(format!("crates/p_{idx}/Cargo.toml")).expect("valid path")
}

fn op_strategy() -> impl Strategy<Value = (OpKind, usize, usize)> {
    (
        prop_oneof![
            Just(OpKind::AddedBody),
            Just(OpKind::AddedSig),
            Just(OpKind::ModifiedBody),
            Just(OpKind::ModifiedSig),
            Just(OpKind::Deleted),
            Just(OpKind::Renamed),
            Just(OpKind::BuildInput),
        ],
        0usize..12,
        0usize..12,
    )
}

fn build_changes(
    ops: &[(OpKind, usize, usize)],
) -> (
    Vec<ChangedFile>,
    BTreeMap<RelativePath, BeforeAfterExtraction>,
) {
    let mut changes = Vec::new();
    let mut map = BTreeMap::new();
    let empty_ok = ExtractionSnapshot::from_surfaces(ExtractionStatus::Ok, Vec::new());
    for &(kind, a, b) in ops {
        match kind {
            OpKind::AddedBody => {
                let path = node_path(a);
                changes.push(ChangedFile::added(path.clone()));
                map.insert(
                    path,
                    BeforeAfterExtraction::from_snapshots(None, Some(empty_ok.clone())),
                );
            }
            OpKind::AddedSig => changes.push(ChangedFile::added(node_path(a))),
            OpKind::ModifiedBody => {
                let path = node_path(a);
                changes.push(ChangedFile::modified(path.clone()));
                map.insert(
                    path,
                    BeforeAfterExtraction::from_snapshots(
                        Some(empty_ok.clone()),
                        Some(empty_ok.clone()),
                    ),
                );
            }
            OpKind::ModifiedSig => changes.push(ChangedFile::modified(node_path(a))),
            OpKind::Deleted => changes.push(ChangedFile::deleted(node_path(a))),
            OpKind::Renamed => {
                changes.push(ChangedFile::renamed(node_path(a), node_path(12 + (b % 6))))
            }
            OpKind::BuildInput => changes.push(ChangedFile::modified(build_path(a % 3))),
        }
    }
    (changes, map)
}

fn graph_from_edges(edges: &[(usize, usize)], limits: InvalidationLimits) -> InvalidationGraph {
    let mut graph = InvalidationGraph::new(limits);
    for i in 0..12 {
        graph.add_file(node_path(i));
    }
    for &(u, v) in edges {
        graph.add_edge(node_path(u), node_path(v));
    }
    graph
}

proptest! {
    #[test]
    fn monotonicity_determinism_and_cycle_safety(
        edges in prop::collection::vec((0usize..12, 0usize..12), 0..32),
        ops in prop::collection::vec(op_strategy(), 0..8),
        max_depth in 0usize..8,
        max_invalidated in 0usize..20,
    ) {
        let limits = InvalidationLimits {
            max_files: 64,
            max_edges: 128,
            max_depth,
            max_invalidated_files: max_invalidated,
        };
        let graph = graph_from_edges(&edges, limits);
        let (changes, map) = build_changes(&ops);
        let classified = classify_changes(&changes, &map).expect("classify");
        let plan = plan_invalidation(&classified, &graph, &limits);

        // Monotonicity: every non-deleted direct edit must appear in files_to_reextract with DirectEdit.
        for change in &classified {
            if change.kind != FileChangeKind::Deleted {
                prop_assert!(plan.files_to_reextract.contains(&change.path));
                prop_assert!(plan.reasons[&change.path].contains(&InvalidationReason::DirectEdit));
            }
        }

        // Sorted & deduplicated invariant + reasons key equivalence.
        let mut sorted = plan.files_to_reextract.clone();
        sorted.sort();
        sorted.dedup();
        prop_assert_eq!(&plan.files_to_reextract, &sorted);
        let reason_keys: Vec<_> = plan.reasons.keys().cloned().collect();
        prop_assert_eq!(&plan.files_to_reextract, &reason_keys);

        // Determinism: reversed edge insertion and reversed change order yield identical plan.
        let rev_edges: Vec<_> = edges.iter().copied().rev().collect();
        let rev_graph = graph_from_edges(&rev_edges, limits);
        let rev_classified: Vec<_> = classified.iter().cloned().rev().collect();
        let rev_plan = plan_invalidation(&rev_classified, &rev_graph, &limits);
        prop_assert_eq!(plan, rev_plan);
    }

    #[test]
    fn cap_hits_always_escalate_fail_closed(
        edges in prop::collection::vec((0usize..8, 0usize..8), 1..20),
        seed in 0usize..8,
        cap in 0usize..3,
    ) {
        let full_limits = InvalidationLimits::default();
        let full_graph = graph_from_edges(&edges, full_limits);
        let changes = [rhumbly_index::ClassifiedChange {
            path: node_path(seed),
            kind: FileChangeKind::Modified,
            scope: ChangeScope::SignatureChange,
        }];
        let full_plan = plan_invalidation(&changes, &full_graph, &full_limits);

        if full_plan.files_to_reextract.len() > cap {
            let tight = InvalidationLimits {
                max_invalidated_files: cap,
                ..full_limits
            };
            let capped_plan = plan_invalidation(&changes, &full_graph, &tight);
            prop_assert!(capped_plan.truncated);
            prop_assert_eq!(capped_plan.mode, InvalidationMode::ProjectRebuild);
            prop_assert!(capped_plan.requires_project_semantic_refresh);
        }

        if full_graph.edge_count() > cap {
            let tight_graph_limits = InvalidationLimits {
                max_edges: cap,
                ..full_limits
            };
            let tight_graph = graph_from_edges(&edges, tight_graph_limits);
            prop_assert!(tight_graph.is_truncated());
            let plan = plan_invalidation(&changes, &tight_graph, &tight_graph_limits);
            prop_assert!(plan.truncated);
            prop_assert_eq!(plan.mode, InvalidationMode::ProjectRebuild);
            prop_assert!(plan.requires_project_semantic_refresh);
        }
    }
}
