use rhumbly_core::Certainty;
use rhumbly_graph::{EdgeKind, GraphFilter, GraphProjection, Node, NodeKind};
use serde_json::{Value, json};
use std::{cmp::Reverse, collections::BTreeMap, fmt::Write as _};

pub(super) fn view(
    graph: &GraphProjection,
    filter: &GraphFilter,
    depth: usize,
    limit: usize,
) -> Value {
    let nodes = || {
        graph
            .nodes()
            .values()
            .filter(|node| filter.node(node) && node.kind == NodeKind::Symbol)
    };
    let dead: Vec<_> = nodes()
        .filter(|_| {
            filter
                .min_certainty
                .is_none_or(|minimum| Certainty::Candidate.at_least(minimum))
        })
        .filter(|node| dead_candidate(graph, node))
        .take(limit + 1)
        .map(|node| evidence(node, Certainty::Candidate))
        .collect();
    let inbound = fan(graph, filter, nodes(), true, limit);
    let outbound = fan(graph, filter, nodes(), false, limit);
    let imports: Vec<_> = graph
        .unused_imports()
        .iter()
        .filter(|(item, _)| {
            filter
                .min_certainty
                .is_none_or(|minimum| item.certainty.at_least(minimum))
                && filter
                    .path_prefix
                    .as_ref()
                    .is_none_or(|filter| filter.matches(&item.path))
        })
        .take(limit + 1)
        .map(|(item, name)| {
            json!({
                "name": name, "path": item.path, "file_hash": item.file_hash.to_string(),
                "byte_range": {"start": item.byte_range.start(), "end": item.byte_range.end()},
                "extractor": item.extractor, "certainty": item.certainty,
            })
        })
        .collect();
    let calls_only = GraphFilter {
        edge_kinds: [EdgeKind::Calls].into(),
        ..filter.clone()
    };
    let mut result = super::views::cycles(graph, &calls_only, depth, limit);
    result["truncated"] = json!(
        result["truncated"] == true
            || graph.unused_imports_truncated()
            || [&dead, &inbound, &outbound, &imports]
                .iter()
                .any(|items| items.len() > limit)
    );
    result["dead_code"] = json!(dead.into_iter().take(limit).collect::<Vec<_>>());
    result["fan_in"] = json!(inbound.into_iter().take(limit).collect::<Vec<_>>());
    result["fan_out"] = json!(outbound.into_iter().take(limit).collect::<Vec<_>>());
    result["unused_imports"] = json!(imports.into_iter().take(limit).collect::<Vec<_>>());
    result["candidate_coverage"] = json!(
        "Dead code: plain private top-level Rust and Go functions. Unused imports: simple private Rust bindings."
    );
    result
}

fn dead_candidate(graph: &GraphProjection, node: &Node) -> bool {
    !graph.nodes_truncated()
        && !graph.edges_truncated()
        && !graph.has_stale_extras()
        && node.attributes.contains_key("private_function")
        && !matches!(node.name.as_str(), "main" | "init")
        && node.path.as_ref().is_some_and(|path| {
            !path.as_str().split('/').any(|segment| {
                matches!(segment, "tests" | "benches" | "examples" | "build.rs")
                    || segment.ends_with("_test.go")
            })
        })
        && [true, false].into_iter().all(|inbound| {
            graph
                .incident_indices(&node.id, inbound)
                .iter()
                .all(|&index| {
                    !matches!(
                        graph.edges()[index].kind,
                        EdgeKind::Tests
                            | EdgeKind::Implements
                            | EdgeKind::ExposesRoute
                            | EdgeKind::DependsOn
                            | EdgeKind::References
                    ) && !(inbound && graph.edges()[index].kind == EdgeKind::Calls)
                })
        })
}

fn fan<'a>(
    graph: &'a GraphProjection,
    filter: &GraphFilter,
    nodes: impl Iterator<Item = &'a Node>,
    inbound: bool,
    limit: usize,
) -> Vec<Value> {
    let mut rows = Vec::new();
    for node in nodes {
        let mut peers = BTreeMap::new();
        for &index in graph.incident_indices(&node.id, inbound) {
            let edge = &graph.edges()[index];
            let peer = if inbound { &edge.source } else { &edge.target };
            if edge.kind == EdgeKind::Calls
                && filter.edge(edge)
                && graph.node(peer).is_some_and(|node| filter.node(node))
            {
                let strength = peers.entry(peer).or_insert(edge.certainty);
                if edge.certainty.at_least(*strength) {
                    *strength = edge.certainty;
                }
            }
        }
        if let Some(certainty) = peers
            .values()
            .copied()
            .min_by_key(|certainty| certainty.strength())
        {
            rows.push((Reverse(peers.len()), &node.id, node, certainty));
        }
    }
    rows.sort_unstable_by_key(|&(count, id, _, _)| (count, id));
    rows.into_iter()
        .take(limit + 1)
        .map(|(Reverse(count), _, node, certainty)| {
            let mut item = evidence(node, certainty);
            item["count"] = json!(count);
            item
        })
        .collect()
}

fn evidence(node: &Node, certainty: Certainty) -> Value {
    json!({
        "id": node.id.as_str(), "name": node.name, "path": node.path, "certainty": certainty,
        "file_hash": node.file_hash.map(|hash| hash.to_string()), "extractor": node.extractor,
        "byte_range": node.byte_range.map(|range| json!({"start": range.start(), "end": range.end()})),
    })
}

pub(super) fn render(text: &mut String, fields: &Value) {
    for label in ["dead_code", "fan_in", "fan_out", "unused_imports"] {
        if let Some(rows) = fields[label].as_array() {
            let _ = write!(text, "\n{label} ({})", rows.len());
            for row in rows {
                let name = super::escaped(row["name"].as_str().unwrap_or(""));
                let path = super::escaped(row["path"].as_str().unwrap_or(""));
                let certainty = row["certainty"].as_str().unwrap_or("");
                let _ = write!(text, "\n  {name} [{path}] {certainty}");
                if let Some(count) = row["count"].as_u64() {
                    let _ = write!(text, " {count}");
                }
            }
        }
    }
}
