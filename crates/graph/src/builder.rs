use crate::{Edge, GraphProjection, Node, NodeId};
use rhumbly_core::CoreError;
use rhumbly_store::{PublishedGeneration, StoreError};
use std::collections::{BTreeMap, btree_map::Entry};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GraphError {
    #[error("graph limit exceeded for {resource} (maximum {limit})")]
    LimitExceeded {
        resource: &'static str,
        limit: usize,
    },
    #[error("invalid graph node id")]
    InvalidNodeId,
    #[error("duplicate graph node {0:?}")]
    DuplicateNode(NodeId),
    #[error("missing graph endpoint {0:?}")]
    MissingEndpoint(NodeId),
    #[error("invalid graph source location")]
    InvalidLocation(#[from] CoreError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

#[derive(Clone, Copy, Debug)]
pub struct GraphLimits {
    pub include_dependency_trees: bool,
    pub max_nodes: usize,
    pub max_edges: usize,
    pub max_evidence_per_edge: usize,
    pub max_attributes_per_node: usize,
}

impl Default for GraphLimits {
    fn default() -> Self {
        Self {
            include_dependency_trees: false,
            max_nodes: 100_000,
            max_edges: 250_000,
            max_evidence_per_edge: 16,
            max_attributes_per_node: 16,
        }
    }
}

pub const INCLUDE_DEPENDENCIES_SETTING: &str = "RHUMBLY_GRAPH_INCLUDE_DEPENDENCIES";

impl GraphLimits {
    /// Uses the process setting shared by Rhumbly CLI, MCP, and daemon graph views.
    pub fn from_environment() -> Self {
        Self {
            include_dependency_trees: std::env::var_os(INCLUDE_DEPENDENCIES_SETTING)
                .is_some_and(|value| value == "1"),
            ..Self::default()
        }
    }
}

pub struct GraphBuilder {
    limits: GraphLimits,
    nodes: BTreeMap<NodeId, Node>,
    edges: Vec<Edge>,
    nodes_truncated: bool,
    edges_truncated: bool,
}

impl GraphBuilder {
    pub fn new(limits: GraphLimits) -> Self {
        Self {
            limits,
            nodes: BTreeMap::new(),
            edges: Vec::new(),
            nodes_truncated: false,
            edges_truncated: false,
        }
    }

    pub fn add_node(&mut self, node: Node) -> Result<(), GraphError> {
        let count = self.nodes.len();
        match self.nodes.entry(node.id.clone()) {
            Entry::Occupied(entry) => return Err(GraphError::DuplicateNode(entry.key().clone())),
            Entry::Vacant(entry) => {
                check("nodes", count, self.limits.max_nodes)?;
                if node.attributes.len() > self.limits.max_attributes_per_node {
                    return Err(limit(
                        "attributes per node",
                        self.limits.max_attributes_per_node,
                    ));
                }
                entry.insert(node);
            }
        }
        Ok(())
    }

    /// Adds a node if `max_nodes` has not been reached; returns `Ok(true)` if added or
    /// already present, or `Ok(false)` if capped (marking `nodes_truncated = true`).
    pub fn try_add_node(&mut self, node: Node) -> Result<bool, GraphError> {
        if self.nodes.contains_key(&node.id) {
            return Ok(true);
        }
        if self.nodes.len() >= self.limits.max_nodes {
            self.nodes_truncated = true;
            return Ok(false);
        }
        if node.attributes.len() > self.limits.max_attributes_per_node {
            return Err(limit(
                "attributes per node",
                self.limits.max_attributes_per_node,
            ));
        }
        self.nodes.insert(node.id.clone(), node);
        Ok(true)
    }

    pub(crate) fn contains_node(&self, id: &NodeId) -> bool {
        self.nodes.contains_key(id)
    }

    pub(crate) fn node_mut(&mut self, id: &NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(id)
    }

    pub(crate) fn mark_nodes_truncated(&mut self) {
        self.nodes_truncated = true;
    }

    pub(crate) fn nodes_truncated(&self) -> bool {
        self.nodes_truncated
    }

    /// Endpoints must already exist. Every accepted edge retains its evidence and certainty.
    pub fn add_edge(&mut self, edge: Edge) -> Result<(), GraphError> {
        check("edges", self.edges.len(), self.limits.max_edges)?;
        self.push_edge(edge)
    }

    /// Adds an edge if `max_edges` has not been reached; otherwise marks the projection truncated
    /// and returns `Ok(false)`. Invalid edges still fail.
    pub fn try_add_edge(&mut self, edge: Edge) -> Result<bool, GraphError> {
        if self.edges.len() >= self.limits.max_edges {
            self.edges_truncated = true;
            return Ok(false);
        }
        self.push_edge(edge)?;
        Ok(true)
    }

    pub(crate) fn mark_edges_truncated(&mut self) {
        self.edges_truncated = true;
    }

    pub(crate) fn edges_truncated(&self) -> bool {
        self.edges_truncated
    }

    fn push_edge(&mut self, mut edge: Edge) -> Result<(), GraphError> {
        if edge.evidence.len() > self.limits.max_evidence_per_edge {
            return Err(limit(
                "evidence per edge",
                self.limits.max_evidence_per_edge,
            ));
        }
        for id in [&edge.source, &edge.target] {
            if !self.nodes.contains_key(id) {
                return Err(GraphError::MissingEndpoint(id.clone()));
            }
        }
        edge.evidence
            .sort_by(|left, right| left.order_key().cmp(&right.order_key()));
        self.edges.push(edge);
        Ok(())
    }

    pub fn build(self) -> GraphProjection {
        self.build_with_generation(None)
    }

    pub(crate) fn build_with_generation(
        mut self,
        generation: Option<PublishedGeneration>,
    ) -> GraphProjection {
        self.edges.sort_unstable_by(|left, right| {
            (
                &left.source,
                &left.target,
                left.kind,
                left.certainty,
                &left.build_context,
            )
                .cmp(&(
                    &right.source,
                    &right.target,
                    right.kind,
                    right.certainty,
                    &right.build_context,
                ))
                .then_with(|| {
                    left.evidence
                        .iter()
                        .map(|item| item.order_key())
                        .cmp(right.evidence.iter().map(|item| item.order_key()))
                })
        });
        let mut outbound = BTreeMap::<_, Vec<_>>::new();
        let mut inbound = BTreeMap::<_, Vec<_>>::new();
        for (index, edge) in self.edges.iter().enumerate() {
            outbound.entry(edge.source.clone()).or_default().push(index);
            inbound.entry(edge.target.clone()).or_default().push(index);
        }
        GraphProjection {
            generation,
            nodes: self.nodes,
            edges: self.edges,
            outbound,
            inbound,
            nodes_truncated: self.nodes_truncated,
            edges_truncated: self.edges_truncated,
            stale_extras: false,
            unused_imports: Vec::new(),
            imports_truncated: false,
            excluded_dependency_roots: Default::default(),
        }
    }
}

fn check(resource: &'static str, count: usize, limit_value: usize) -> Result<(), GraphError> {
    if count >= limit_value {
        return Err(limit(resource, limit_value));
    }
    Ok(())
}

pub(crate) fn limit(resource: &'static str, limit: usize) -> GraphError {
    GraphError::LimitExceeded { resource, limit }
}
