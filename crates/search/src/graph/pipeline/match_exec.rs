use super::{PipelineRow, PipelineVal, RowBindings, convert::build_query_match};
use crate::{
    deadline::Deadline,
    query::{Chain, Direction, EdgeKind as QueryEdgeKind, Hop, Node, Stage, glob},
};
use rhumbly_core::{RelativePath, Revision};
use rhumbly_graph::{
    Edge, EdgeKind as GraphEdgeKind, GraphProjection, Node as GraphNode, NodeId, NodeKind,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct MatchContext<'a> {
    pub(super) graph: &'a GraphProjection,
    pub(super) verified_paths: &'a BTreeSet<&'a RelativePath>,
    pub(super) revision: Option<&'a Revision>,
    pub(super) deadline: Deadline,
    pub(super) row_cap: usize,
    pub(super) expansions_left: Option<usize>,
    pub(super) reasons: &'a mut BTreeSet<&'static str>,
    pub(super) timed_out: &'a mut bool,
}

impl MatchContext<'_> {
    fn charge_expansion(&mut self) -> bool {
        if self.deadline.expired() {
            *self.timed_out = true;
            return false;
        }
        self.expansions_left = self.expansions_left.and_then(|left| left.checked_sub(1));
        if self.expansions_left.is_none() {
            self.reasons.insert("row_cap");
            return false;
        }
        true
    }

    fn stopped(&self) -> bool {
        *self.timed_out || self.expansions_left.is_none()
    }
}

pub(super) fn run_match_stage(
    ctx: &mut MatchContext<'_>,
    rows: Vec<PipelineRow>,
    stage: &Stage,
) -> Vec<PipelineRow> {
    let Stage::Match {
        optional,
        patterns,
        predicate,
    } = stage
    else {
        return rows;
    };
    let introduced = collect_new_aliases(patterns, rows.first());
    let mut next_rows = Vec::new();
    for row in rows {
        if ctx.deadline.expired() {
            *ctx.timed_out = true;
            break;
        }
        if next_rows.len() >= ctx.row_cap {
            ctx.reasons.insert("row_cap");
            break;
        }
        let mut matched = Vec::new();
        expand_patterns(ctx, patterns, &row, &mut matched);
        matched.retain(|candidate| {
            predicate.as_ref().is_none_or(|pred| {
                let bindings = RowBindings {
                    graph: ctx.graph,
                    revision: ctx.revision,
                    row: candidate,
                };
                pred.matches(&bindings)
            })
        });
        if matched.is_empty() && *optional && !ctx.stopped() {
            let mut preserved = row;
            for alias in &introduced {
                preserved
                    .bindings
                    .entry(alias.clone())
                    .or_insert(PipelineVal::Null);
            }
            next_rows.push(preserved);
        } else {
            let space = ctx.row_cap.saturating_sub(next_rows.len());
            if matched.len() > space {
                ctx.reasons.insert("row_cap");
                next_rows.extend(matched.into_iter().take(space));
                break;
            }
            next_rows.extend(matched);
        }
        if ctx.stopped() {
            break;
        }
    }
    next_rows
}

fn collect_new_aliases(patterns: &[Chain], sample: Option<&PipelineRow>) -> BTreeSet<String> {
    let mut aliases = BTreeSet::new();
    for chain in patterns {
        aliases.insert(chain.first.alias.clone());
        for (hop, node) in &chain.hops {
            if let Some(alias) = &hop.alias {
                aliases.insert(alias.clone());
            }
            aliases.insert(node.alias.clone());
        }
    }
    if let Some(sample) = sample {
        for existing in sample.bindings.keys() {
            aliases.remove(existing);
        }
    }
    aliases
}

fn expand_patterns(
    ctx: &mut MatchContext<'_>,
    patterns: &[Chain],
    row: &PipelineRow,
    out: &mut Vec<PipelineRow>,
) {
    if !ctx.charge_expansion() {
        return;
    }
    if out.len() >= ctx.row_cap {
        ctx.reasons.insert("row_cap");
        return;
    }
    let Some((chain, remaining)) = patterns.split_first() else {
        out.push(row.clone());
        return;
    };
    if remaining.is_empty() {
        match_chain(ctx, chain, row, out);
        return;
    }
    let mut chain_rows = Vec::new();
    match_chain(ctx, chain, row, &mut chain_rows);
    for extended in chain_rows {
        if ctx.stopped() || out.len() >= ctx.row_cap {
            break;
        }
        expand_patterns(ctx, remaining, &extended, out);
    }
}

fn match_chain(
    ctx: &mut MatchContext<'_>,
    chain: &Chain,
    base: &PipelineRow,
    out: &mut Vec<PipelineRow>,
) {
    let starts = start_nodes(ctx, &chain.first, base);
    for start_id in starts {
        if ctx.stopped() {
            break;
        }
        if out.len() >= ctx.row_cap {
            ctx.reasons.insert("row_cap");
            break;
        }
        let mut row = base.clone();
        row.bindings.insert(
            chain.first.alias.clone(),
            PipelineVal::Node(start_id.clone()),
        );
        let mut visited = vec![start_id.clone()];
        let mut chain_edges = Vec::new();
        let mut chain_nodes = vec![(chain.first.alias.clone(), start_id.clone())];
        walk_hops(
            ctx,
            chain,
            0,
            &start_id,
            &mut row,
            &mut visited,
            &mut chain_nodes,
            &mut chain_edges,
            out,
        );
    }
}

fn start_nodes(ctx: &MatchContext<'_>, filter: &Node, base: &PipelineRow) -> Vec<NodeId> {
    let graph = ctx.graph;
    let matches = |node: &GraphNode| grounded(ctx, node) && node_matches(filter, node);
    if let Some(bound) = base.bindings.get(&filter.alias) {
        return match bound {
            PipelineVal::Node(id) if graph.node(id).is_some_and(matches) => {
                vec![id.clone()]
            }
            _ => Vec::new(),
        };
    }
    graph
        .nodes()
        .iter()
        .filter(|(_, node)| matches(node))
        .map(|(id, _)| id.clone())
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn walk_hops(
    ctx: &mut MatchContext<'_>,
    chain: &Chain,
    hop_idx: usize,
    current_id: &NodeId,
    row: &mut PipelineRow,
    visited: &mut Vec<NodeId>,
    chain_nodes: &mut Vec<(String, NodeId)>,
    chain_edges: &mut Vec<(usize, bool)>,
    out: &mut Vec<PipelineRow>,
) {
    if !ctx.charge_expansion() {
        return;
    }
    if out.len() >= ctx.row_cap {
        ctx.reasons.insert("row_cap");
        return;
    }
    if hop_idx == chain.hops.len() {
        let mut finished = row.clone();
        finished.last_chain = Some(build_query_match(
            ctx.graph,
            ctx.revision,
            chain_nodes,
            chain_edges,
        ));
        out.push(finished);
        return;
    }
    let (hop, target_filter) = &chain.hops[hop_idx];
    let mut path_edges = Vec::new();
    walk_segment(
        ctx,
        chain,
        hop_idx,
        hop,
        target_filter,
        current_id,
        0,
        row,
        visited,
        &mut path_edges,
        chain_nodes,
        chain_edges,
        out,
    );
}

#[allow(clippy::too_many_arguments)]
fn walk_segment(
    ctx: &mut MatchContext<'_>,
    chain: &Chain,
    hop_idx: usize,
    hop: &Hop,
    target_filter: &Node,
    current_id: &NodeId,
    depth: usize,
    row: &mut PipelineRow,
    visited: &mut Vec<NodeId>,
    path_edges: &mut Vec<(usize, bool)>,
    chain_nodes: &mut Vec<(String, NodeId)>,
    chain_edges: &mut Vec<(usize, bool)>,
    out: &mut Vec<PipelineRow>,
) {
    if !ctx.charge_expansion() {
        return;
    }
    if depth >= hop.min && depth > 0 && target_matches(ctx.graph, target_filter, current_id, row) {
        let prev_target = row.bindings.get(&target_filter.alias).cloned();
        let prev_edge = hop
            .alias
            .as_ref()
            .and_then(|alias| row.bindings.get(alias).cloned());
        row.bindings.insert(
            target_filter.alias.clone(),
            PipelineVal::Node(current_id.clone()),
        );
        if let Some(alias) = &hop.alias {
            let val = if hop.variable {
                PipelineVal::EdgeList(path_edges.clone())
            } else {
                PipelineVal::Edge {
                    index: path_edges[0].0,
                    reversed: path_edges[0].1,
                }
            };
            row.bindings.insert(alias.clone(), val);
        }
        let prev_nodes_len = chain_nodes.len();
        let prev_edges_len = chain_edges.len();
        chain_nodes.extend(path_edges.iter().take(path_edges.len() - 1).map(
            |&(index, reversed)| {
                let edge = &ctx.graph.edges()[index];
                (
                    String::new(),
                    if reversed {
                        edge.source.clone()
                    } else {
                        edge.target.clone()
                    },
                )
            },
        ));
        chain_nodes.push((target_filter.alias.clone(), current_id.clone()));
        chain_edges.extend_from_slice(path_edges);
        walk_hops(
            ctx,
            chain,
            hop_idx + 1,
            current_id,
            row,
            visited,
            chain_nodes,
            chain_edges,
            out,
        );
        chain_nodes.truncate(prev_nodes_len);
        chain_edges.truncate(prev_edges_len);
        restore_binding(&mut row.bindings, &target_filter.alias, prev_target);
        if let Some(alias) = &hop.alias {
            restore_binding(&mut row.bindings, alias, prev_edge);
        }
    }
    if ctx.stopped() || depth >= hop.max || out.len() >= ctx.row_cap {
        return;
    }
    let cycle_safe = chain.hops.iter().any(|(segment, _)| segment.variable);
    for (edge_idx, next_id, reversed) in adjacent_edges(ctx, current_id, hop) {
        if cycle_safe && visited.contains(&next_id) {
            continue;
        }
        visited.push(next_id.clone());
        path_edges.push((edge_idx, reversed));
        walk_segment(
            ctx,
            chain,
            hop_idx,
            hop,
            target_filter,
            &next_id,
            depth + 1,
            row,
            visited,
            path_edges,
            chain_nodes,
            chain_edges,
            out,
        );
        path_edges.pop();
        visited.pop();
        if ctx.stopped() || out.len() >= ctx.row_cap {
            break;
        }
    }
}

fn restore_binding(
    bindings: &mut BTreeMap<String, PipelineVal>,
    alias: &str,
    previous: Option<PipelineVal>,
) {
    match previous {
        Some(val) => {
            bindings.insert(alias.to_owned(), val);
        }
        None => {
            bindings.remove(alias);
        }
    }
}

fn target_matches(graph: &GraphProjection, filter: &Node, id: &NodeId, row: &PipelineRow) -> bool {
    if let Some(bound) = row.bindings.get(&filter.alias) {
        match bound {
            PipelineVal::Node(bound_id) if bound_id == id => {}
            _ => return false,
        }
    }
    graph
        .node(id)
        .is_some_and(|node| node_matches(filter, node))
}

fn adjacent_edges(ctx: &MatchContext<'_>, id: &NodeId, hop: &Hop) -> Vec<(usize, NodeId, bool)> {
    let graph = ctx.graph;
    let mut results = Vec::new();
    let edges = graph.edges();
    if hop.direction != Direction::Incoming {
        for &index in graph.incident_indices(id, false) {
            let edge = &edges[index];
            if traversable(ctx, edge, &edge.target, &hop.kinds) {
                results.push((index, edge.target.clone(), false));
            }
        }
    }
    if hop.direction != Direction::Outgoing {
        for &index in graph.incident_indices(id, true) {
            let edge = &edges[index];
            if traversable(ctx, edge, &edge.source, &hop.kinds)
                && (hop.direction == Direction::Incoming || edge.source != edge.target)
            {
                results.push((index, edge.source.clone(), true));
            }
        }
    }
    results
}

fn grounded(ctx: &MatchContext<'_>, node: &GraphNode) -> bool {
    node.path
        .as_ref()
        .is_none_or(|path| ctx.verified_paths.contains(path))
}

fn traversable(
    ctx: &MatchContext<'_>,
    edge: &Edge,
    next: &NodeId,
    kinds: &[QueryEdgeKind],
) -> bool {
    edge_matches_kinds(edge, kinds)
        && edge
            .evidence
            .iter()
            .all(|evidence| ctx.verified_paths.contains(&evidence.path))
        && ctx.graph.node(next).is_some_and(|node| grounded(ctx, node))
}

fn edge_matches_kinds(edge: &Edge, kinds: &[QueryEdgeKind]) -> bool {
    kinds.iter().any(|&kind| match kind {
        QueryEdgeKind::Calls => edge.kind == GraphEdgeKind::Calls,
        QueryEdgeKind::Extends => edge.kind == GraphEdgeKind::Extends,
        QueryEdgeKind::Implements => edge.kind == GraphEdgeKind::Implements,
        QueryEdgeKind::Defines => edge.kind == GraphEdgeKind::Defines,
        QueryEdgeKind::DependsOn => edge.kind == GraphEdgeKind::DependsOn,
        QueryEdgeKind::Tests => edge.kind == GraphEdgeKind::Tests,
        QueryEdgeKind::ExposesRoute => edge.kind == GraphEdgeKind::ExposesRoute,
        QueryEdgeKind::References => edge.kind == GraphEdgeKind::References,
        QueryEdgeKind::Imports => edge.kind == GraphEdgeKind::Imports,
    })
}

pub(super) fn node_matches(filter: &Node, node: &GraphNode) -> bool {
    if let Some(label) = filter.label
        && node.kind != label
    {
        return false;
    }
    if let Some(sym_kind) = filter.kind {
        let actual = node.attributes.get("symbol_kind").map(String::as_str);
        if node.kind != NodeKind::Symbol || actual != Some(sym_kind.as_str()) {
            return false;
        }
    }
    if let Some(lang) = filter.language
        && node.language != Some(lang)
    {
        return false;
    }
    if let Some(pattern) = &filter.name
        && !glob(pattern, &node.name)
    {
        return false;
    }
    if let Some(pattern) = &filter.path
        && !node
            .path
            .as_ref()
            .is_some_and(|path| glob(pattern, path.as_str()))
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests;
