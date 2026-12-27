use super::{
    GraphEdge, GraphLimitsDto, GraphMode, GraphNode, GraphQuery, GraphTotalsDto, GraphView,
    KindFilter, Provenance, meets_certainty,
    scan::{CollectedFile, CollectedSnapshot, RawEdge},
    weaker_certainty,
};
use rhumbly_core::{Certainty, Freshness, RelativePath};
use rhumbly_store::CallSnapshot;
use std::collections::{BTreeMap, BTreeSet};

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
    let depth = choose_depth(&collected.files, query.max_nodes);
    let mut groups: BTreeMap<String, GroupAcc> = BTreeMap::new();
    for file in &collected.files {
        let key = group_key(&file.path, depth);
        groups.entry(key).or_default().push_file(file, query.kind);
    }
    let total_nodes = groups.len();
    let mut reasons: BTreeSet<String> = collected.truncation_reasons.iter().cloned().collect();
    if matches!(query.kind, Some(KindFilter::File)) {
        groups.clear();
    }
    let nodes = build_group_nodes(&groups, query.max_nodes, revision.as_deref(), &mut reasons);
    let kept_ids: BTreeSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let all_edges = aggregate_edges(&collected.edges, depth, query, &kept_ids);
    let total_edges = all_edges.len();
    let mut edges = all_edges;
    if edges.len() > query.max_edges {
        edges.truncate(query.max_edges);
        reasons.insert("max_edges".to_owned());
    }
    let truncation_reasons: Vec<String> = reasons.into_iter().collect();
    GraphView {
        schema: "rhumbly.ui.graph.v1",
        mode: GraphMode::Aggregated,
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

fn choose_depth(files: &[CollectedFile], max_nodes: usize) -> usize {
    for depth in [usize::MAX, 3, 2, 1] {
        let distinct: BTreeSet<String> = files.iter().map(|f| group_key(&f.path, depth)).collect();
        if distinct.len() <= max_nodes {
            return depth;
        }
    }
    1
}

fn group_key(path: &RelativePath, depth: usize) -> String {
    let raw = path.as_str();
    let Some((dir, _)) = raw.rsplit_once('/') else {
        return ".".to_owned();
    };
    if depth == usize::MAX {
        return dir.to_owned();
    }
    dir.split('/').take(depth).collect::<Vec<_>>().join("/")
}

#[derive(Default)]
struct GroupAcc {
    file_count: usize,
    symbol_count: usize,
    reference_count: usize,
    kind_counts: BTreeMap<String, usize>,
    first_path: Option<String>,
    first_hash: Option<String>,
}

impl GroupAcc {
    fn push_file(&mut self, file: &CollectedFile, kind_filter: Option<KindFilter>) {
        self.file_count += 1;
        self.reference_count += file.reference_count;
        if self.first_path.is_none() {
            self.first_path = Some(file.path.as_str().to_owned());
            self.first_hash = file.file_hash.map(|h| h.to_string());
        }
        for def in &file.definitions {
            if let Some(KindFilter::Symbol(wanted)) = kind_filter
                && def.symbol.kind != wanted
            {
                continue;
            }
            self.symbol_count += 1;
            *self
                .kind_counts
                .entry(def.symbol.kind.as_str().to_owned())
                .or_insert(0) += 1;
        }
    }
}

fn build_group_nodes(
    groups: &BTreeMap<String, GroupAcc>,
    max_nodes: usize,
    revision: Option<&str>,
    reasons: &mut BTreeSet<String>,
) -> Vec<GraphNode> {
    let mut nodes = Vec::with_capacity(groups.len().min(max_nodes));
    for (key, acc) in groups {
        if nodes.len() >= max_nodes {
            reasons.insert("max_nodes".to_owned());
            break;
        }
        nodes.push(GraphNode {
            id: format!("group:{key}"),
            node_type: "group",
            kind: "module".to_owned(),
            label: key.clone(),
            path: acc.first_path.clone(),
            language: None,
            file_count: Some(acc.file_count),
            symbol_count: Some(acc.symbol_count),
            reference_count: Some(acc.reference_count),
            kind_counts: Some(acc.kind_counts.clone()),
            provenance: Provenance {
                revision: revision.map(str::to_owned),
                file_hash: acc.first_hash.clone(),
                range: None,
                extractor: "rhumbly-ui-aggregator".to_owned(),
                certainty: Certainty::Explicit,
            },
        });
    }
    nodes
}

struct EdgeAcc {
    weight: usize,
    edge_kind_counts: BTreeMap<String, usize>,
    certainty_counts: BTreeMap<String, usize>,
    min_certainty: Certainty,
    provenance: Provenance,
}

fn aggregate_edges(
    raw_edges: &[RawEdge],
    depth: usize,
    query: &GraphQuery,
    kept_ids: &BTreeSet<&str>,
) -> Vec<GraphEdge> {
    let mut map: BTreeMap<(String, String), EdgeAcc> = BTreeMap::new();
    for edge in raw_edges {
        if !edge_matches_query(edge, query) {
            continue;
        }
        let src = format!("group:{}", group_key(&edge.source_path, depth));
        let dst = format!("group:{}", group_key(&edge.target_path, depth));
        if !kept_ids.contains(src.as_str()) || !kept_ids.contains(dst.as_str()) {
            continue;
        }
        let entry = map.entry((src, dst)).or_insert_with(|| EdgeAcc {
            weight: 0,
            edge_kind_counts: BTreeMap::new(),
            certainty_counts: BTreeMap::new(),
            min_certainty: edge.certainty,
            provenance: edge.provenance.clone(),
        });
        entry.weight += 1;
        *entry
            .edge_kind_counts
            .entry(edge.kind.to_owned())
            .or_insert(0) += 1;
        *entry
            .certainty_counts
            .entry(edge.certainty.as_str().to_owned())
            .or_insert(0) += 1;
        entry.min_certainty = weaker_certainty(entry.min_certainty, edge.certainty);
        entry.provenance.certainty = entry.min_certainty;
    }
    let mut edges: Vec<GraphEdge> = map
        .into_iter()
        .map(|((source, target), acc)| GraphEdge {
            id: format!("agg:{source}->{target}"),
            source,
            target,
            kind: "aggregated".to_owned(),
            weight: acc.weight,
            certainty: acc.min_certainty,
            edge_kind_counts: Some(acc.edge_kind_counts),
            certainty_counts: Some(acc.certainty_counts),
            provenance: acc.provenance,
        })
        .collect();
    edges.sort_by(|a, b| (b.weight, &a.source, &a.target).cmp(&(a.weight, &b.source, &b.target)));
    edges
}

fn edge_matches_query(edge: &RawEdge, query: &GraphQuery) -> bool {
    if !meets_certainty(edge.certainty, query.min_certainty) {
        return false;
    }
    match query.kind {
        Some(KindFilter::Contains) => edge.kind == "contains",
        Some(KindFilter::Calls) => edge.kind == "calls",
        Some(KindFilter::MacroCall) => edge.kind == "macro_call",
        Some(KindFilter::Inherits) => edge.kind == "inherits",
        Some(KindFilter::Group) | Some(KindFilter::File) => false,
        Some(KindFilter::Symbol(_)) | None => edge.kind != "contains",
    }
}
