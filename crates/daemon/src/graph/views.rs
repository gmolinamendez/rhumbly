use rhumbly_graph::{Direction, GraphFilter, GraphProjection, Node};
use serde_json::{Value, json};
use std::{cmp::Reverse, collections::BTreeMap};

type Counts<'a> = BTreeMap<&'a str, usize>;

pub(super) fn schema(graph: &GraphProjection, filter: &GraphFilter) -> Value {
    let (labels, relationship_types) = rhumbly_search::query::cypher_schema();
    let mut node_kinds: Counts<'_> = labels.iter().map(|&label| (label, 0)).collect();
    let mut edge_kinds: Counts<'_> = relationship_types.iter().map(|&kind| (kind, 0)).collect();
    for node in graph.nodes().values().filter(|node| filter.node(node)) {
        increment(&mut node_kinds, node.kind.as_str());
    }
    for edge in graph.edges().iter().filter(|edge| filter.edge(edge)) {
        if graph
            .node(&edge.source)
            .is_some_and(|node| filter.node(node))
            && graph
                .node(&edge.target)
                .is_some_and(|node| filter.node(node))
        {
            increment(&mut edge_kinds, edge.kind.as_str());
        }
    }
    json!({
        "node_kinds": node_kinds,
        "edge_kinds": edge_kinds,
        "labels": labels,
        "relationship_types": relationship_types,
    })
}

pub(super) fn summary(graph: &GraphProjection, filter: &GraphFilter, limit: usize) -> Value {
    let mut node_kinds = Counts::new();
    let mut edge_kinds = Counts::new();
    let mut nodes_by_certainty = Counts::new();
    let mut edges_by_certainty = Counts::new();
    let mut files = Counts::new();
    let mut modules = Counts::new();
    for node in graph.nodes().values().filter(|node| filter.node(node)) {
        increment(&mut node_kinds, node.kind.as_str());
        increment(&mut nodes_by_certainty, node.certainty.as_str());
    }
    for edge in graph.edges().iter().filter(|edge| filter.edge(edge)) {
        let (Some(source), Some(target)) = (graph.node(&edge.source), graph.node(&edge.target))
        else {
            continue;
        };
        if !filter.node(source) || !filter.node(target) {
            continue;
        }
        increment(&mut edge_kinds, edge.kind.as_str());
        increment(&mut edges_by_certainty, edge.certainty.as_str());
        let paths = [
            source.path.as_ref().map(|path| path.as_str()),
            target.path.as_ref().map(|path| path.as_str()),
        ];
        count_endpoints(&mut files, paths);
        count_endpoints(
            &mut modules,
            paths.map(|path| {
                path.map(|path| path.split_once('/').map_or(".", |(module, _)| module))
            }),
        );
    }
    let truncated = files.len() > limit || modules.len() > limit;
    json!({
        "total_nodes": node_kinds.values().sum::<usize>(), "total_edges": edge_kinds.values().sum::<usize>(),
        "nodes_by_kind": node_kinds, "edges_by_kind": edge_kinds,
        "nodes_by_certainty": nodes_by_certainty, "edges_by_certainty": edges_by_certainty,
        "hotspot_files": hotspots(files, limit), "hotspot_modules": hotspots(modules, limit),
        "truncated": truncated,
    })
}

fn increment<'a>(counts: &mut Counts<'a>, key: &'a str) {
    *counts.entry(key).or_default() += 1;
}

fn count_endpoints<'a>(counts: &mut Counts<'a>, [source, target]: [Option<&'a str>; 2]) {
    if let Some(source) = source {
        increment(counts, source);
    }
    if target != source
        && let Some(target) = target
    {
        increment(counts, target);
    }
}

fn hotspots(counts: Counts<'_>, limit: usize) -> Vec<Value> {
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_unstable_by_key(|&(path, count)| (Reverse(count), path));
    counts
        .into_iter()
        .take(limit)
        .map(|(path, count)| json!({"path": path, "incident_edges": count}))
        .collect()
}

pub(super) fn aggregate(
    graph: &GraphProjection,
    filter: &GraphFilter,
    depth: usize,
    limit: usize,
) -> Value {
    let view = graph.aggregate_by_prefix(depth, filter);
    let total_edges = view.edges.len();
    let total_clusters = view.clusters.len();
    let clusters: BTreeMap<_, _> = view.clusters.into_iter().take(limit).collect();
    let edges: Vec<_> = view.edges.into_iter()
        .filter(|edge| clusters.contains_key(&edge.source) && clusters.contains_key(&edge.target))
        .take(limit)
        .map(|edge| json!({"source": edge.source, "target": edge.target, "kind": edge.kind.as_str(), "count": edge.count, "certainty": edge.certainty}))
        .collect();
    json!({
        "truncated": clusters.len() < total_clusters || edges.len() < total_edges,
        "clusters": clusters, "edges": edges,
    })
}

pub(super) fn neighborhood(
    graph: &GraphProjection,
    filter: &GraphFilter,
    key: &str,
    direction: Direction,
    depth: usize,
    limit: usize,
) -> Result<Value, super::GraphRequestError> {
    let start = resolve_node(graph, filter, key)?;
    let view = graph.neighborhood(&start.id, direction, depth, limit, filter);
    let nodes: Vec<_> = view.nodes.into_iter().map(|hit| {
        let node = hit.node;
        json!({
            "id": node.id.as_str(), "name": node.name, "qualified_name": node.qualified_name,
            "kind": node.kind.as_str(), "path": node.path, "depth": hit.depth,
            "certainty": node.certainty, "file_hash": node.file_hash.map(|hash| hash.to_string()),
            "byte_range": node.byte_range.map(|range| json!({"start": range.start(), "end": range.end()})), "extractor": node.extractor,
        })
    }).collect();
    Ok(json!({"node": start.id.as_str(), "nodes": nodes, "truncated": view.truncated}))
}

fn resolve_node<'a>(
    graph: &'a GraphProjection,
    filter: &GraphFilter,
    key: &str,
) -> Result<&'a Node, super::GraphRequestError> {
    if let Ok(id) = key.parse()
        && let Some(node) = graph.node(&id)
    {
        if !filter.node(node) {
            return Err(super::GraphRequestError::OutsidePath);
        }
        return Ok(node);
    }
    let mut matches = graph.nodes().values().filter(|node| {
        filter.node(node) && (node.name == key || node.qualified_name.as_deref() == Some(key))
    });
    let node = matches
        .next()
        .ok_or(super::GraphRequestError::NodeNotFound)?;
    if matches.next().is_some() {
        return Err(super::GraphRequestError::AmbiguousNode);
    }
    Ok(node)
}

pub(super) fn cycles(
    graph: &GraphProjection,
    filter: &GraphFilter,
    depth: usize,
    limit: usize,
) -> Value {
    let view = graph.find_cycles(limit, depth, filter);
    let cycles: Vec<Vec<_>> = view
        .cycles
        .into_iter()
        .map(|cycle| cycle.into_iter().map(|id| id.as_str()).collect())
        .collect();
    json!({"cycles": cycles, "truncated": view.truncated})
}
