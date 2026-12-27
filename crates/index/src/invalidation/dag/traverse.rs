use super::{
    ChangeScope, ClassifiedChange, FileChangeKind, InvalidationGraph, InvalidationLimits,
    InvalidationMode, InvalidationPlan, InvalidationReason,
};
use rhumbly_core::RelativePath;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub(super) fn run_plan(
    changes: &[ClassifiedChange],
    graph: &InvalidationGraph,
    limits: &InvalidationLimits,
) -> InvalidationPlan {
    let inputs = ChangeInputs::from_changes(changes);
    let mut state = PlanState::new(&inputs.non_deleted_edits);
    if !inputs.build_inputs.is_empty() {
        apply_build_input_rebuild(&inputs, graph, limits, &mut state);
    } else if !inputs.reverse_seeds.is_empty() {
        apply_reverse_dependents(&inputs, graph, limits, &mut state);
    } else if state.invalidated.len() > limits.max_invalidated_files {
        state.escalate_overflow();
    }
    state.finish()
}

struct ChangeInputs {
    non_deleted_edits: BTreeSet<RelativePath>,
    deleted_paths: BTreeSet<RelativePath>,
    build_inputs: BTreeSet<RelativePath>,
    reverse_seeds: BTreeSet<(RelativePath, InvalidationReason)>,
}

impl ChangeInputs {
    fn from_changes(changes: &[ClassifiedChange]) -> Self {
        let mut inputs = Self {
            non_deleted_edits: BTreeSet::new(),
            deleted_paths: BTreeSet::new(),
            build_inputs: BTreeSet::new(),
            reverse_seeds: BTreeSet::new(),
        };
        for change in changes {
            inputs.record(change);
        }
        inputs
            .deleted_paths
            .retain(|path| !inputs.non_deleted_edits.contains(path));
        inputs
    }

    fn record(&mut self, change: &ClassifiedChange) {
        if change.kind == FileChangeKind::Deleted {
            self.deleted_paths.insert(change.path.clone());
        } else {
            self.non_deleted_edits.insert(change.path.clone());
        }
        match &change.scope {
            ChangeScope::BuildInput => {
                self.build_inputs.insert(change.path.clone());
            }
            ChangeScope::SignatureChange => {
                self.reverse_seeds.insert((
                    change.path.clone(),
                    InvalidationReason::SignatureDependency(change.path.clone()),
                ));
            }
            ChangeScope::Deleted => {
                self.reverse_seeds.insert((
                    change.path.clone(),
                    InvalidationReason::DeletedDependency(change.path.clone()),
                ));
            }
            ChangeScope::Renamed { from } => {
                self.deleted_paths.insert(from.clone());
                self.reverse_seeds.insert((
                    from.clone(),
                    InvalidationReason::DeletedDependency(from.clone()),
                ));
                self.reverse_seeds.insert((
                    change.path.clone(),
                    InvalidationReason::SignatureDependency(change.path.clone()),
                ));
            }
            ChangeScope::BodyOnly => {}
        }
    }
}

struct PlanState {
    mode: InvalidationMode,
    invalidated: BTreeSet<RelativePath>,
    reasons: BTreeMap<RelativePath, BTreeSet<InvalidationReason>>,
    requires_project_semantic_refresh: bool,
    truncated: bool,
}

impl PlanState {
    fn new(direct_edits: &BTreeSet<RelativePath>) -> Self {
        let mut invalidated = BTreeSet::new();
        let mut reasons = BTreeMap::new();
        for path in direct_edits {
            invalidated.insert(path.clone());
            reasons
                .entry(path.clone())
                .or_insert_with(BTreeSet::new)
                .insert(InvalidationReason::DirectEdit);
        }
        Self {
            mode: InvalidationMode::FileLocal,
            invalidated,
            reasons,
            requires_project_semantic_refresh: false,
            truncated: false,
        }
    }

    fn add_reason(&mut self, path: &RelativePath, reason: InvalidationReason) {
        self.reasons.entry(path.clone()).or_default().insert(reason);
    }

    fn escalate_overflow(&mut self) {
        self.mode = InvalidationMode::ProjectRebuild;
        self.requires_project_semantic_refresh = true;
        self.truncated = true;
        for reasons in self.reasons.values_mut() {
            reasons.insert(InvalidationReason::BoundedOverflowFallback);
        }
    }

    fn finish(self) -> InvalidationPlan {
        let reasons = self
            .reasons
            .into_iter()
            .map(|(path, set)| (path, set.into_iter().collect()))
            .collect();
        InvalidationPlan {
            mode: self.mode,
            files_to_reextract: self.invalidated.into_iter().collect(),
            reasons,
            requires_project_semantic_refresh: self.requires_project_semantic_refresh,
            truncated: self.truncated,
        }
    }
}

fn graph_over_bounds(graph: &InvalidationGraph, limits: &InvalidationLimits) -> bool {
    graph.is_truncated()
        || graph.file_count() > limits.max_files
        || graph.edge_count() > limits.max_edges
}

fn apply_build_input_rebuild(
    inputs: &ChangeInputs,
    graph: &InvalidationGraph,
    limits: &InvalidationLimits,
    state: &mut PlanState,
) {
    state.mode = InvalidationMode::ProjectRebuild;
    state.requires_project_semantic_refresh = true;
    let mut overflow =
        graph_over_bounds(graph, limits) || state.invalidated.len() > limits.max_invalidated_files;
    for edit in &inputs.non_deleted_edits {
        for build_path in &inputs.build_inputs {
            state.add_reason(
                edit,
                InvalidationReason::BuildInputChanged(build_path.clone()),
            );
        }
    }
    for file in graph.files() {
        if inputs.deleted_paths.contains(file) {
            continue;
        }
        if !state.invalidated.contains(file) {
            if state.invalidated.len() >= limits.max_invalidated_files {
                overflow = true;
                break;
            }
            state.invalidated.insert(file.clone());
        }
        for build_path in &inputs.build_inputs {
            state.add_reason(
                file,
                InvalidationReason::BuildInputChanged(build_path.clone()),
            );
        }
    }
    if overflow {
        state.escalate_overflow();
    }
}

fn apply_reverse_dependents(
    inputs: &ChangeInputs,
    graph: &InvalidationGraph,
    limits: &InvalidationLimits,
    state: &mut PlanState,
) {
    state.mode = InvalidationMode::ReverseDependent;
    if graph_over_bounds(graph, limits) || state.invalidated.len() > limits.max_invalidated_files {
        state.escalate_overflow();
        return;
    }
    let mut traversal = Traversal::new(&inputs.reverse_seeds);
    while let Some((current, depth, root_reason)) = traversal.queue.pop_front() {
        let Some(dependents) = graph.dependents_of(&current) else {
            continue;
        };
        if traversal.visit_neighbors(dependents, depth, &root_reason, inputs, limits, state) {
            state.escalate_overflow();
            return;
        }
    }
}

struct Traversal {
    visited: BTreeSet<RelativePath>,
    queue: VecDeque<(RelativePath, usize, InvalidationReason)>,
}

impl Traversal {
    fn new(seeds: &BTreeSet<(RelativePath, InvalidationReason)>) -> Self {
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        for (seed, reason) in seeds {
            if visited.insert(seed.clone()) {
                queue.push_back((seed.clone(), 0usize, reason.clone()));
            }
        }
        Self { visited, queue }
    }

    fn visit_neighbors(
        &mut self,
        dependents: &BTreeSet<RelativePath>,
        depth: usize,
        root_reason: &InvalidationReason,
        inputs: &ChangeInputs,
        limits: &InvalidationLimits,
        state: &mut PlanState,
    ) -> bool {
        for dependent in dependents {
            if inputs.deleted_paths.contains(dependent) {
                continue;
            }
            if self.visited.contains(dependent) {
                if state.invalidated.contains(dependent)
                    && root_reason.source_path() != Some(dependent)
                {
                    state.add_reason(dependent, root_reason.clone());
                }
                continue;
            }
            if depth >= limits.max_depth
                || (!state.invalidated.contains(dependent)
                    && state.invalidated.len() >= limits.max_invalidated_files)
            {
                return true;
            }
            self.visited.insert(dependent.clone());
            state.invalidated.insert(dependent.clone());
            state.add_reason(dependent, root_reason.clone());
            self.queue
                .push_back((dependent.clone(), depth + 1, root_reason.clone()));
        }
        false
    }
}
