use super::super::report;
use crate::{
    calls::pack::Pack,
    query::{
        EdgeKind as QueryEdgeKind, Evidence, OutputRow, QueryMatch, QueryNode, QueryNodeKind, Range,
    },
};
use rhumbly_core::{Language, Revision, SymbolKind};
use rhumbly_graph::{
    Edge as GraphEdge, EdgeKind as GraphEdgeKind, GraphProjection, Node as GraphNode, NodeId,
    NodeKind,
};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn emit_output(
    output: OutputRow,
    pack: &mut Pack,
    results: &mut Vec<QueryMatch>,
    projected: &mut Vec<BTreeMap<String, Value>>,
) {
    match output {
        OutputRow::Projected(row) => {
            let cost = report::pretty_cost(&row) + report::value_growth(&row);
            if pack.offer(cost) {
                projected.push(row);
            }
        }
        OutputRow::Path(path) => {
            let cost = report::pretty_cost(&path)
                + path
                    .nodes
                    .iter()
                    .map(|node| {
                        report::terminal_growth(&node.qualified_name)
                            + node
                                .path
                                .as_ref()
                                .map_or(0, |p| report::terminal_growth(p.as_str()))
                            + report::terminal_growth(&node.provenance.extractor)
                    })
                    .sum::<usize>()
                + path
                    .edges
                    .iter()
                    .map(|edge| {
                        report::terminal_growth(edge.path.as_str())
                            + report::terminal_growth(&edge.provenance.extractor)
                    })
                    .sum::<usize>();
            if pack.offer(cost) {
                results.push(path);
            }
        }
    }
}

pub(super) fn build_query_match(
    graph: &GraphProjection,
    revision: Option<&Revision>,
    chain_nodes: &[(String, NodeId)],
    chain_edges: &[(usize, bool)],
) -> QueryMatch {
    let nodes = chain_nodes
        .iter()
        .filter_map(|(alias, id)| {
            graph
                .node(id)
                .map(|node| to_query_node(alias, node, revision))
        })
        .collect();
    let edges = chain_edges
        .iter()
        .filter_map(|&(index, reversed)| {
            graph
                .edges()
                .get(index)
                .and_then(|edge| to_query_edge(edge, reversed, revision))
        })
        .collect();
    QueryMatch { nodes, edges }
}

pub(super) fn to_query_node(
    alias: &str,
    node: &GraphNode,
    revision: Option<&Revision>,
) -> QueryNode {
    let kind = if node.kind == NodeKind::Symbol {
        node.attributes
            .get("symbol_kind")
            .and_then(|kind| kind.parse::<SymbolKind>().ok())
            .map_or(QueryNodeKind::Node(NodeKind::Symbol), QueryNodeKind::Symbol)
    } else {
        QueryNodeKind::Node(node.kind)
    };
    QueryNode {
        alias: alias.to_owned(),
        kind,
        language: node.language.map_or("", Language::as_str),
        name: node.name.clone(),
        qualified_name: node
            .qualified_name
            .clone()
            .unwrap_or_else(|| node.name.clone()),
        category: node.attributes.get("category").cloned(),
        target: node.attributes.get("target").cloned(),
        path: node.path.clone(),
        byte_range: node.byte_range.map(Range::from),
        provenance: Evidence {
            revision: revision.cloned(),
            file_hash: node.file_hash,
            extractor: node.extractor.clone().unwrap_or_default(),
            certainty: node.certainty,
        },
    }
}

pub(super) fn to_query_edge(
    edge: &GraphEdge,
    reversed: bool,
    revision: Option<&Revision>,
) -> Option<crate::query::QueryEdge> {
    let ev = edge.evidence.first()?;
    let kind = match edge.kind {
        GraphEdgeKind::Calls => QueryEdgeKind::Calls,
        GraphEdgeKind::Defines => QueryEdgeKind::Defines,
        GraphEdgeKind::Extends => QueryEdgeKind::Extends,
        GraphEdgeKind::Implements => QueryEdgeKind::Implements,
        GraphEdgeKind::Imports => QueryEdgeKind::Imports,
        GraphEdgeKind::DependsOn => QueryEdgeKind::DependsOn,
        GraphEdgeKind::References => QueryEdgeKind::References,
        GraphEdgeKind::Tests => QueryEdgeKind::Tests,
        GraphEdgeKind::ExposesRoute => QueryEdgeKind::ExposesRoute,
        GraphEdgeKind::UsesSchema | GraphEdgeKind::Documents | GraphEdgeKind::Deploys => {
            QueryEdgeKind::References
        }
    };
    Some(crate::query::QueryEdge {
        kind,
        path: ev.path.clone(),
        byte_range: ev.byte_range.into(),
        provenance: Evidence {
            revision: revision.cloned(),
            file_hash: Some(ev.file_hash),
            extractor: ev.extractor.clone(),
            certainty: edge.certainty,
        },
        resolution: "graph_projection",
        resolver: "rhumbly.graph/1",
        reversed,
    })
}
