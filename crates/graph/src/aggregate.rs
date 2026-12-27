use crate::{EdgeKind, GraphFilter, GraphProjection, Node};
use rhumbly_core::Certainty;
use std::collections::BTreeMap;

/// Aggregated relationship summary between two clusters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AggregatedEdge {
    pub source: String,
    pub target: String,
    pub kind: EdgeKind,
    pub count: usize,
    pub certainty: BTreeMap<Certainty, usize>,
}

/// Large-graph cluster view aggregated by path prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AggregatedView {
    pub clusters: BTreeMap<String, usize>,
    pub edges: Vec<AggregatedEdge>,
}

impl GraphProjection {
    /// Collapses filtered nodes into path-prefix clusters of up to `depth` segments.
    pub fn aggregate_by_prefix(&self, depth: usize, filter: &GraphFilter) -> AggregatedView {
        let mut clusters = BTreeMap::new();
        let mut node_cluster = BTreeMap::new();
        for (id, node) in &self.nodes {
            if !filter.node(node) {
                continue;
            }
            let key = cluster_key(node, depth);
            *clusters.entry(key.clone()).or_insert(0) += 1;
            node_cluster.insert(id, key);
        }
        let mut grouped: BTreeMap<(&str, &str, EdgeKind), AggregatedEdge> = BTreeMap::new();
        for edge in &self.edges {
            if !filter.edge(edge) {
                continue;
            }
            let (Some(source), Some(target)) = (
                node_cluster.get(&edge.source),
                node_cluster.get(&edge.target),
            ) else {
                continue;
            };
            let entry = grouped
                .entry((source.as_str(), target.as_str(), edge.kind))
                .or_insert_with(|| AggregatedEdge {
                    source: source.clone(),
                    target: target.clone(),
                    kind: edge.kind,
                    count: 0,
                    certainty: BTreeMap::new(),
                });
            entry.count += 1;
            *entry.certainty.entry(edge.certainty).or_insert(0) += 1;
        }
        AggregatedView {
            clusters,
            edges: grouped.into_values().collect(),
        }
    }
}

fn cluster_key(node: &Node, depth: usize) -> String {
    let Some(path) = &node.path else {
        return format!("<{}>", node.kind.as_str());
    };
    if depth == 0 {
        return String::from(".");
    }
    let mut parts = path.as_str().split('/').take(depth);
    let Some(first) = parts.next() else {
        return String::from(".");
    };
    let mut key = String::from(first);
    for segment in parts {
        key.push('/');
        key.push_str(segment);
    }
    key
}
