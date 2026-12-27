mod traverse;

use super::{ChangeScope, ClassifiedChange, FileChangeKind};
use rhumbly_core::RelativePath;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// Resource limits bounding dependency graph construction and invalidation traversal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidationLimits {
    /// Maximum tracked files in [`InvalidationGraph`].
    pub max_files: usize,
    /// Maximum directed dependency edges in [`InvalidationGraph`].
    pub max_edges: usize,
    /// Maximum reverse-dependency traversal depth from any changed seed.
    pub max_depth: usize,
    /// Maximum files placed in [`InvalidationPlan::files_to_reextract`] before fail-closed fallback.
    pub max_invalidated_files: usize,
}

impl Default for InvalidationLimits {
    fn default() -> Self {
        Self {
            max_files: 200_000,
            max_edges: 1_000_000,
            max_depth: 64,
            max_invalidated_files: 50_000,
        }
    }
}

/// Overall invalidation strategy selected by the planner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InvalidationMode {
    /// Re-extract only the modified file(s); no reverse dependents are affected.
    FileLocal,
    /// Re-extract modified files and their bounded transitive reverse dependents.
    ReverseDependent,
    /// Trigger a full project-level semantic rebuild (build input edit or bounded overflow).
    ProjectRebuild,
}

/// Why a file is included in an [`InvalidationPlan`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InvalidationReason {
    /// The file itself was added, modified, or renamed to this path.
    DirectEdit,
    /// A build, toolchain, or dependency manifest changed.
    BuildInputChanged(RelativePath),
    /// A file this path depends on changed its declared signature surface.
    SignatureDependency(RelativePath),
    /// A file this path depends on was deleted or renamed away.
    DeletedDependency(RelativePath),
    /// Graph or traversal bounds were exceeded; escalated fail-closed to project rebuild.
    BoundedOverflowFallback,
}

impl InvalidationReason {
    pub(super) fn source_path(&self) -> Option<&RelativePath> {
        match self {
            Self::BuildInputChanged(path)
            | Self::SignatureDependency(path)
            | Self::DeletedDependency(path) => Some(path),
            Self::DirectEdit | Self::BoundedOverflowFallback => None,
        }
    }
}

/// Deterministic, bounded invalidation plan produced from classified changes and a DAG.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InvalidationPlan {
    /// Selected invalidation scope.
    pub mode: InvalidationMode,
    /// Sorted, deduplicated list of files to re-extract.
    pub files_to_reextract: Vec<RelativePath>,
    /// Per-file reasons explaining why each invalidated file was included.
    pub reasons: BTreeMap<RelativePath, Vec<InvalidationReason>>,
    /// True when project-wide semantic adapters/analyzers must refresh.
    pub requires_project_semantic_refresh: bool,
    /// True when graph construction or BFS traversal hit a configured bound.
    pub truncated: bool,
}

/// Bounded directed reverse-dependency graph (`provider -> dependent_files`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidationGraph {
    limits: InvalidationLimits,
    files: BTreeSet<RelativePath>,
    dependents: BTreeMap<RelativePath, BTreeSet<RelativePath>>,
    edge_count: usize,
    truncated: bool,
}

impl InvalidationGraph {
    /// Creates an empty graph bounded by `limits`.
    pub fn new(limits: InvalidationLimits) -> Self {
        Self {
            limits,
            files: BTreeSet::new(),
            dependents: BTreeMap::new(),
            edge_count: 0,
            truncated: false,
        }
    }

    /// Registers a file node, returning false and marking the graph truncated if `max_files` is hit.
    pub fn add_file(&mut self, path: RelativePath) -> bool {
        if self.files.contains(&path) {
            return true;
        }
        if self.files.len() >= self.limits.max_files {
            self.truncated = true;
            return false;
        }
        self.files.insert(path);
        true
    }

    /// Adds a directed edge `provider -> dependent`, ignoring self-loops and enforcing bounds.
    pub fn add_edge(&mut self, provider: RelativePath, dependent: RelativePath) -> bool {
        if !self.add_file(provider.clone()) || !self.add_file(dependent.clone()) {
            return false;
        }
        if provider == dependent {
            return true;
        }
        if self
            .dependents
            .get(&provider)
            .is_some_and(|nodes| nodes.contains(&dependent))
        {
            return true;
        }
        if self.edge_count >= self.limits.max_edges {
            self.truncated = true;
            return false;
        }
        self.dependents
            .entry(provider)
            .or_default()
            .insert(dependent);
        self.edge_count += 1;
        true
    }

    /// Marks the graph as truncated when upstream snapshot loading exceeded a bound.
    pub fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    /// All registered files in sorted order.
    pub fn files(&self) -> &BTreeSet<RelativePath> {
        &self.files
    }

    /// Direct reverse dependents of `path`, if any.
    pub fn dependents_of(&self, path: &RelativePath) -> Option<&BTreeSet<RelativePath>> {
        self.dependents.get(path)
    }

    /// Number of registered file nodes.
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Number of unique directed edges.
    pub fn edge_count(&self) -> usize {
        self.edge_count
    }

    /// True if `max_files` or `max_edges` was hit during graph construction.
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }
}

/// Computes a deterministic, fail-closed [`InvalidationPlan`] from classified changes and `graph`.
pub fn plan_invalidation(
    changes: &[ClassifiedChange],
    graph: &InvalidationGraph,
    limits: &InvalidationLimits,
) -> InvalidationPlan {
    traverse::run_plan(changes, graph, limits)
}
