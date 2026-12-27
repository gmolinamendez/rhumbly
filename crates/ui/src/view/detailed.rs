use super::{
    GraphEdge, GraphLimitsDto, GraphMode, GraphNode, GraphQuery, GraphTotalsDto, GraphView,
    KindFilter, Provenance, RangeDto, meets_certainty,
    scan::{CollectedFile, CollectedSnapshot, RawEdge, file_node_id, symbol_label, symbol_node_id},
};
use rhumbly_core::Freshness;
use rhumbly_store::{CallDefinition, CallSnapshot};
use std::collections::BTreeSet;

pub(super) fn build(
    snapshot: &CallSnapshot<'_>,
    freshness: Freshness,
    query: &GraphQuery,
    collected: &CollectedSnapshot,
) -> GraphView {
    let revision = snapshot
        .generation
        .revision
        .as_ref()
        .map(|r| r.as_str().to_owned());
    let mut reasons: BTreeSet<String> = collected.truncation_reasons.iter().cloned().collect();
    let candidate_nodes = build_candidate_nodes(&collected.files, query, revision.as_deref());
    let total_nodes = candidate_nodes.len();
    let mut nodes = candidate_nodes;
    if nodes.len() > query.max_nodes {
        nodes.truncate(query.max_nodes);
        reasons.insert("max_nodes".to_owned());
    }
    let kept_ids: BTreeSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let candidate_edges = filter_edges(&collected.edges, query, &kept_ids);
    let total_edges = candidate_edges.len();
    let mut edges = candidate_edges;
    if edges.len() > query.max_edges {
        edges.truncate(query.max_edges);
        reasons.insert("max_edges".to_owned());
    }
    let truncation_reasons: Vec<String> = reasons.into_iter().collect();
    GraphView {
        schema: "rhumbly.ui.graph.v1",
        mode: GraphMode::Detailed,
        generation: Some(snapshot.generation.id),
        revision,
        freshness,
        limits: GraphLimitsDto {
            max_nodes: query.max_nodes,
            max_edges: query.max_edges,
        },
        truncated: !truncation_reasons.is_empty(),
        truncation_reasons,
        totals: GraphTotalsDto {
            total_nodes,
            total_edges,
            returned_nodes: nodes.len(),
            returned_edges: edges.len(),
        },
        nodes,
        edges,
    }
}

fn build_candidate_nodes(
    files: &[CollectedFile],
    query: &GraphQuery,
    revision: Option<&str>,
) -> Vec<GraphNode> {
    let mut nodes = Vec::new();
    let include_files = match query.kind {
        Some(KindFilter::File) => true,
        Some(KindFilter::Symbol(_)) | Some(KindFilter::Group) => false,
        _ => true,
    };
    let wanted_symbol_kind = match query.kind {
        Some(KindFilter::Symbol(kind)) => Some(kind),
        Some(KindFilter::File) | Some(KindFilter::Group) => {
            return collect_only_files(files, include_files, revision);
        }
        _ => None,
    };
    for file in files {
        if include_files {
            nodes.push(file_node(file, revision));
        }
        for def in &file.definitions {
            if wanted_symbol_kind.is_some_and(|k| def.symbol.kind != k) {
                continue;
            }
            nodes.push(symbol_node(file, def, revision));
        }
    }
    nodes
}

fn collect_only_files(
    files: &[CollectedFile],
    include_files: bool,
    revision: Option<&str>,
) -> Vec<GraphNode> {
    if !include_files {
        return Vec::new();
    }
    files.iter().map(|f| file_node(f, revision)).collect()
}

fn file_node(file: &CollectedFile, revision: Option<&str>) -> GraphNode {
    GraphNode {
        id: file_node_id(&file.path),
        node_type: "file",
        kind: "file".to_owned(),
        label: file.path.as_str().to_owned(),
        path: Some(file.path.as_str().to_owned()),
        language: file.language.map(|l| l.as_str().to_owned()),
        file_count: None,
        symbol_count: Some(file.definitions.len()),
        reference_count: Some(file.reference_count),
        kind_counts: None,
        provenance: Provenance {
            revision: revision.map(str::to_owned),
            file_hash: file.file_hash.map(|h| h.to_string()),
            range: None,
            extractor: "rhumbly-workspace".to_owned(),
            certainty: rhumbly_core::Certainty::Explicit,
        },
    }
}

fn symbol_node(file: &CollectedFile, def: &CallDefinition, revision: Option<&str>) -> GraphNode {
    GraphNode {
        id: symbol_node_id(&file.path, def.extraction_id, def.ordinal),
        node_type: "symbol",
        kind: def.symbol.kind.as_str().to_owned(),
        label: symbol_label(def),
        path: Some(file.path.as_str().to_owned()),
        language: Some(def.symbol.language.clone()),
        file_count: None,
        symbol_count: None,
        reference_count: None,
        kind_counts: None,
        provenance: Provenance {
            revision: revision.map(str::to_owned),
            file_hash: Some(def.symbol.file_hash.to_string()),
            range: def.symbol.range.map(|r| RangeDto {
                start: r.start(),
                end: r.end(),
            }),
            extractor: def.symbol.extractor.clone(),
            certainty: rhumbly_core::Certainty::Explicit,
        },
    }
}

fn filter_edges(
    raw_edges: &[RawEdge],
    query: &GraphQuery,
    kept_ids: &BTreeSet<&str>,
) -> Vec<GraphEdge> {
    let mut edges: Vec<GraphEdge> = raw_edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| edge_matches(edge, query, kept_ids))
        .map(|(index, edge)| GraphEdge {
            id: format!(
                "edge:{index}:{}:{}->{}",
                edge.kind, edge.source_id, edge.target_id
            ),
            source: edge.source_id.clone(),
            target: edge.target_id.clone(),
            kind: edge.kind.to_owned(),
            weight: 1,
            certainty: edge.certainty,
            edge_kind_counts: None,
            certainty_counts: None,
            provenance: edge.provenance.clone(),
        })
        .collect();
    edges.sort_by(|a, b| {
        (
            &a.source,
            &a.target,
            &a.kind,
            a.provenance.range.map(|r| r.start),
        )
            .cmp(&(
                &b.source,
                &b.target,
                &b.kind,
                b.provenance.range.map(|r| r.start),
            ))
    });
    edges
}

fn edge_matches(edge: &RawEdge, query: &GraphQuery, kept_ids: &BTreeSet<&str>) -> bool {
    if !meets_certainty(edge.certainty, query.min_certainty) {
        return false;
    }
    if !kept_ids.contains(edge.source_id.as_str()) || !kept_ids.contains(edge.target_id.as_str()) {
        return false;
    }
    match query.kind {
        Some(KindFilter::Contains) => edge.kind == "contains",
        Some(KindFilter::Calls) => edge.kind == "calls",
        Some(KindFilter::MacroCall) => edge.kind == "macro_call",
        Some(KindFilter::Inherits) => edge.kind == "inherits",
        _ => true,
    }
}
