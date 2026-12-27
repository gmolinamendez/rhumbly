use crate::GraphError;
use rhumbly_core::{ByteRange, Certainty, ContentHash, Language, RelativePath};
use rhumbly_store::PublishedGeneration;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    str::FromStr,
};

/// Maximum length in bytes of a validated [`NodeId`].
pub const MAX_NODE_ID_BYTES: usize = 4096;

/// Opaque, validated identity scoped to a projection's repository.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(String);

impl NodeId {
    /// Validates a non-empty, bounded node identifier with no control or NUL characters.
    pub fn new(value: impl Into<String>) -> Result<Self, GraphError> {
        let value = value.into();
        if value.is_empty()
            || value.len() > MAX_NODE_ID_BYTES
            || value.contains('\0')
            || value.chars().any(char::is_control)
        {
            return Err(GraphError::InvalidNodeId);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for NodeId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for NodeId {
    type Err = GraphError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NodeKind {
    Symbol,
    File,
    Package,
    Route,
    Service,
    Document,
    Schema,
    Test,
    Infrastructure,
}

impl NodeKind {
    /// Returns the stable kind label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Symbol => "symbol",
            Self::File => "file",
            Self::Package => "package",
            Self::Route => "route",
            Self::Service => "service",
            Self::Document => "document",
            Self::Schema => "schema",
            Self::Test => "test",
            Self::Infrastructure => "infrastructure",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    pub name: String,
    pub qualified_name: Option<String>,
    pub language: Option<Language>,
    pub path: Option<RelativePath>,
    pub file_hash: Option<ContentHash>,
    pub byte_range: Option<ByteRange>,
    pub extractor: Option<String>,
    pub certainty: Certainty,
    pub attributes: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EdgeKind {
    Calls,
    Defines,
    Implements,
    Extends,
    Imports,
    DependsOn,
    References,
    Tests,
    ExposesRoute,
    UsesSchema,
    Documents,
    Deploys,
}

impl EdgeKind {
    /// Returns the stable edge kind label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Calls => "calls",
            Self::Defines => "defines",
            Self::Implements => "implements",
            Self::Extends => "extends",
            Self::Imports => "imports",
            Self::DependsOn => "depends_on",
            Self::References => "references",
            Self::Tests => "tests",
            Self::ExposesRoute => "exposes_route",
            Self::UsesSchema => "uses_schema",
            Self::Documents => "documents",
            Self::Deploys => "deploys",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub path: RelativePath,
    pub file_hash: ContentHash,
    pub byte_range: ByteRange,
    pub extractor: String,
    pub certainty: Certainty,
}

impl Evidence {
    pub(crate) fn order_key(&self) -> (&RelativePath, &[u8; 32], u64, u64, &str, Certainty) {
        (
            &self.path,
            self.file_hash.as_bytes(),
            self.byte_range.start(),
            self.byte_range.end(),
            &self.extractor,
            self.certainty,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub source: NodeId,
    pub target: NodeId,
    pub kind: EdgeKind,
    pub certainty: Certainty,
    pub evidence: Vec<Evidence>,
    pub build_context: Option<String>,
}

/// Empty kind sets allow all kinds. A path filter matches a file, directory or glob and
/// applies to both edge endpoints. Certainty filtering keeps edges at least as strong as `min_certainty`.
#[derive(Clone, Debug, Default)]
pub struct GraphFilter {
    pub node_kinds: BTreeSet<NodeKind>,
    pub edge_kinds: BTreeSet<EdgeKind>,
    pub min_certainty: Option<Certainty>,
    pub path_prefix: Option<rhumbly_workspace::PathFilter>,
}

impl GraphFilter {
    /// Reports whether the node matches the kind and path filters.
    pub fn node(&self, node: &Node) -> bool {
        (self.node_kinds.is_empty() || self.node_kinds.contains(&node.kind))
            && self.path_prefix.as_ref().is_none_or(|filter| {
                node.path
                    .as_ref()
                    .map_or_else(|| filter.includes_root(), |path| filter.matches(path))
            })
    }

    /// Reports whether the edge matches the kind and certainty filters.
    pub fn edge(&self, edge: &Edge) -> bool {
        (self.edge_kinds.is_empty() || self.edge_kinds.contains(&edge.kind))
            && self
                .min_certainty
                .is_none_or(|minimum| edge.certainty.at_least(minimum))
    }
}

/// Canonically ordered immutable graph and, for store projections, its pinned generation.
/// Snapshot metadata grounds the nodes, edges and all derived views.
#[derive(Debug)]
pub struct GraphProjection {
    pub(crate) generation: Option<PublishedGeneration>,
    pub(crate) nodes: BTreeMap<NodeId, Node>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) outbound: BTreeMap<NodeId, Vec<usize>>,
    pub(crate) inbound: BTreeMap<NodeId, Vec<usize>>,
    pub(crate) nodes_truncated: bool,
    pub(crate) edges_truncated: bool,
    pub(crate) stale_extras: bool,
    pub(crate) imports_truncated: bool,
    pub(crate) unused_imports: Vec<(Evidence, String)>,
    pub(crate) excluded_dependency_roots: BTreeSet<String>,
}

impl GraphProjection {
    pub fn generation(&self) -> Option<&PublishedGeneration> {
        self.generation.as_ref()
    }

    pub fn nodes(&self) -> &BTreeMap<NodeId, Node> {
        &self.nodes
    }

    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// Reports whether projection stopped adding nodes after reaching `GraphLimits::max_nodes`.
    pub fn nodes_truncated(&self) -> bool {
        self.nodes_truncated
    }

    /// Reports whether projection stopped adding edges after reaching `GraphLimits::max_edges`.
    pub fn edges_truncated(&self) -> bool {
        self.edges_truncated
    }

    /// Indexed dependency roots omitted by the effective graph settings.
    pub fn excluded_dependency_roots(&self) -> &BTreeSet<String> {
        &self.excluded_dependency_roots
    }

    /// Reports whether any workspace file failed hash verification while projecting extras.
    pub fn has_stale_extras(&self) -> bool {
        self.stale_extras
    }

    /// Returns a node by identifier if present in this projection.
    pub fn node(&self, id: &NodeId) -> Option<&Node> {
        self.nodes.get(id)
    }

    /// Returns edge indices incident to `id` in deterministic edge order.
    pub fn incident_indices(&self, id: &NodeId, reverse: bool) -> &[usize] {
        let index = if reverse {
            &self.inbound
        } else {
            &self.outbound
        };
        index.get(id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn eligible(&self, id: &NodeId, filter: &GraphFilter) -> bool {
        self.nodes.get(id).is_some_and(|node| filter.node(node))
    }

    pub(crate) fn incident(
        &self,
        id: &NodeId,
        reverse: bool,
    ) -> impl Iterator<Item = (&NodeId, &Edge)> {
        let index = if reverse {
            &self.inbound
        } else {
            &self.outbound
        };
        index.get(id).into_iter().flatten().map(move |&index| {
            let edge = &self.edges[index];
            (if reverse { &edge.source } else { &edge.target }, edge)
        })
    }
}
