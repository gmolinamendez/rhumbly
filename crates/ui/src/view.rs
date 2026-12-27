//! Read-only graph exploration views and hash-verified evidence (FR-08, FR-11, FR-14).

mod aggregate;
mod detailed;
mod evidence;
mod health;
mod scan;

pub use evidence::{EvidenceError, EvidenceRequest, EvidenceView, load_evidence};
pub use health::{HealthCounts, HealthView, LanguageCoverageDto, load_health};

use crate::UiError;
use rhumbly_core::{Certainty, Freshness, SymbolKind};
use rhumbly_index::{PublishedState, read_published_calls, status};
use serde::Serialize;
use std::{path::Path, str::FromStr, time::Duration};

/// Hard upper bound on returned graph nodes.
pub const MAX_GRAPH_NODES: usize = 500;
/// Hard upper bound on returned graph edges.
pub const MAX_GRAPH_EDGES: usize = 2000;
/// Default node limit when `max_nodes` is omitted.
pub const DEFAULT_GRAPH_NODES: usize = 200;
/// Default edge limit when `max_edges` is omitted.
pub const DEFAULT_GRAPH_EDGES: usize = 500;
/// Maximum verified source snippet size returned by `/api/evidence` (4 KiB).
pub const MAX_EVIDENCE_BYTES: usize = 4096;

/// Graph projection mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphMode {
    /// Directory/module grouped view for large repositories.
    Aggregated,
    /// File and symbol node-edge view with full provenance.
    Detailed,
}

impl FromStr for GraphMode {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "aggregated" => Ok(Self::Aggregated),
            "detailed" => Ok(Self::Detailed),
            _ => Err("mode must be 'aggregated' or 'detailed'"),
        }
    }
}

/// Filter on node kind or edge kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KindFilter {
    /// Match a declared `SymbolKind`.
    Symbol(SymbolKind),
    /// Match file nodes.
    File,
    /// Match aggregated module/directory group nodes.
    Group,
    /// Match structural containment edges.
    Contains,
    /// Match candidate call edges.
    Calls,
    /// Match candidate macro-call edges.
    MacroCall,
    /// Match candidate inheritance/impl edges.
    Inherits,
}

impl FromStr for KindFilter {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "file" => Ok(Self::File),
            "group" => Ok(Self::Group),
            "contains" => Ok(Self::Contains),
            "calls" => Ok(Self::Calls),
            "macro_call" => Ok(Self::MacroCall),
            "inherits" => Ok(Self::Inherits),
            other => other
                .parse::<SymbolKind>()
                .map(Self::Symbol)
                .map_err(|_| "unknown kind filter"),
        }
    }
}

/// Validated parameters for `GET /api/graph`.
#[derive(Clone, Debug)]
pub struct GraphQuery {
    /// Projection mode (`aggregated` or `detailed`).
    pub mode: GraphMode,
    /// Optional repository-relative path prefix filter.
    pub prefix: Option<String>,
    /// Optional symbol, node, or edge kind filter.
    pub kind: Option<KindFilter>,
    /// Minimum certainty included on returned edges.
    pub min_certainty: Certainty,
    /// Effective node cap (clamped to `1..=500`).
    pub max_nodes: usize,
    /// Effective edge cap (clamped to `1..=2000`).
    pub max_edges: usize,
}

impl Default for GraphQuery {
    fn default() -> Self {
        Self {
            mode: GraphMode::Aggregated,
            prefix: None,
            kind: None,
            min_certainty: Certainty::Candidate,
            max_nodes: DEFAULT_GRAPH_NODES,
            max_edges: DEFAULT_GRAPH_EDGES,
        }
    }
}

/// Half-open byte range serialized in provenance records.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct RangeDto {
    /// Inclusive start offset in canonical UTF-8 bytes.
    pub start: u64,
    /// Exclusive end offset in canonical UTF-8 bytes.
    pub end: u64,
}

/// Source-grounding metadata attached to every returned node and edge (FR-11).
#[derive(Clone, Debug, Serialize)]
pub struct Provenance {
    /// Git revision of the pinned generation, when available.
    pub revision: Option<String>,
    /// BLAKE3 digest of the grounding file, when applicable.
    pub file_hash: Option<String>,
    /// Canonical byte range within that file, when applicable.
    pub range: Option<RangeDto>,
    /// Extractor or projection label that produced the fact.
    pub extractor: String,
    /// Evidence certainty class (never promoted beyond observed evidence).
    pub certainty: Certainty,
}

/// Graph response returned by `/api/graph`.
#[derive(Debug, Serialize)]
pub struct GraphView {
    /// Versioned response schema.
    pub schema: &'static str,
    /// Active projection mode.
    pub mode: GraphMode,
    /// Pinned generation identifier.
    pub generation: Option<i64>,
    /// Pinned Git revision.
    pub revision: Option<String>,
    /// Workspace freshness against the pinned generation.
    pub freshness: Freshness,
    /// Effective caps enforced for this response.
    pub limits: GraphLimitsDto,
    /// Whether any node, edge, or scan limit truncated the graph.
    pub truncated: bool,
    /// Explicit reasons when `truncated` is true.
    pub truncation_reasons: Vec<String>,
    /// Node and edge counts before and after capping.
    pub totals: GraphTotalsDto,
    /// Bounded, deterministically ordered nodes.
    pub nodes: Vec<GraphNode>,
    /// Bounded, deterministically ordered edges.
    pub edges: Vec<GraphEdge>,
}

/// Effective node/edge caps for a graph query.
#[derive(Debug, Serialize)]
pub struct GraphLimitsDto {
    /// Effective node cap (`<= 500`).
    pub max_nodes: usize,
    /// Effective edge cap (`<= 2000`).
    pub max_edges: usize,
}

/// Total and returned node/edge counts.
#[derive(Debug, Serialize)]
pub struct GraphTotalsDto {
    /// Nodes considered before `max_nodes` truncation.
    pub total_nodes: usize,
    /// Edges considered before `max_edges` truncation.
    pub total_edges: usize,
    /// Nodes included in `nodes`.
    pub returned_nodes: usize,
    /// Edges included in `edges`.
    pub returned_edges: usize,
}

/// One node in either aggregated or detailed mode.
#[derive(Clone, Debug, Serialize)]
pub struct GraphNode {
    /// Deterministic node identifier.
    pub id: String,
    /// Node role: `"group"`, `"file"`, or `"symbol"`.
    pub node_type: &'static str,
    /// Node kind (`"module"`, `"file"`, or `SymbolKind` label).
    pub kind: String,
    /// Display label.
    pub label: String,
    /// Repository-relative file path, when applicable.
    pub path: Option<String>,
    /// Language label, when applicable.
    pub language: Option<String>,
    /// Number of files represented (present on `"group"` nodes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_count: Option<usize>,
    /// Number of symbols represented (present on `"group"` nodes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol_count: Option<usize>,
    /// Number of references represented (present on `"group"` nodes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_count: Option<usize>,
    /// Breakdown of symbol kinds inside a `"group"` node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind_counts: Option<std::collections::BTreeMap<String, usize>>,
    /// FR-11 provenance for this node.
    pub provenance: Provenance,
}

/// One directed edge in either aggregated or detailed mode.
#[derive(Clone, Debug, Serialize)]
pub struct GraphEdge {
    /// Deterministic edge identifier.
    pub id: String,
    /// Source node ID.
    pub source: String,
    /// Target node ID.
    pub target: String,
    /// Relationship kind (`"contains"`, `"calls"`, `"macro_call"`, `"inherits"`, `"aggregated"`).
    pub kind: String,
    /// Number of underlying relationships represented (`1` in detailed mode).
    pub weight: usize,
    /// Certainty class (minimum certainty across aggregated edges; never promoted).
    pub certainty: Certainty,
    /// Counts by edge kind when aggregated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge_kind_counts: Option<std::collections::BTreeMap<String, usize>>,
    /// Counts by certainty class when aggregated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub certainty_counts: Option<std::collections::BTreeMap<String, usize>>,
    /// FR-11 provenance anchoring this edge.
    pub provenance: Provenance,
}

/// Numeric certainty ordering from weakest (`unresolved`) to strongest (`verified_static`).
pub(crate) const fn certainty_rank(certainty: Certainty) -> u8 {
    match certainty {
        Certainty::Unresolved => 0,
        Certainty::Candidate => 1,
        Certainty::Inferred => 2,
        Certainty::Explicit => 3,
        Certainty::VerifiedStatic => 4,
    }
}

/// Returns whether `certainty` satisfies `minimum`.
pub(crate) const fn meets_certainty(certainty: Certainty, minimum: Certainty) -> bool {
    certainty_rank(certainty) >= certainty_rank(minimum)
}

/// Returns the weaker of two certainties so aggregation never promotes evidence.
pub(crate) const fn weaker_certainty(left: Certainty, right: Certainty) -> Certainty {
    if certainty_rank(left) <= certainty_rank(right) {
        left
    } else {
        right
    }
}

/// Builds a bounded, deterministic graph view over the pinned published generation.
pub fn load_graph(
    workspace_root: &Path,
    query: &GraphQuery,
    timeout: Duration,
) -> Result<GraphView, UiError> {
    let status_report = status(workspace_root)?;
    let state = read_published_calls(workspace_root, timeout, |_, snapshot| {
        let freshness = health::snapshot_freshness(snapshot, &status_report);
        let collected = scan::collect_snapshot(snapshot, query)?;
        Ok(match query.mode {
            GraphMode::Aggregated => aggregate::build(snapshot, freshness, query, &collected),
            GraphMode::Detailed => detailed::build(snapshot, freshness, query, &collected),
        })
    })?;
    match state {
        PublishedState::Available { snapshot, .. } => Ok(snapshot),
        PublishedState::Unavailable(_) | PublishedState::RootMismatch { .. } => {
            Ok(empty_graph(query))
        }
    }
}

fn empty_graph(query: &GraphQuery) -> GraphView {
    GraphView {
        schema: "rhumbly.ui.graph.v1",
        mode: query.mode,
        generation: None,
        revision: None,
        freshness: Freshness::Unavailable,
        limits: GraphLimitsDto {
            max_nodes: query.max_nodes,
            max_edges: query.max_edges,
        },
        truncated: false,
        truncation_reasons: Vec::new(),
        totals: GraphTotalsDto {
            total_nodes: 0,
            total_edges: 0,
            returned_nodes: 0,
            returned_edges: 0,
        },
        nodes: Vec::new(),
        edges: Vec::new(),
    }
}
