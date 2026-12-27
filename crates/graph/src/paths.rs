use crate::{Edge, GraphFilter, GraphProjection, NodeId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Bounded shortest directed paths with per-edge evidence.
#[derive(Debug, PartialEq, Eq)]
pub struct Paths<'a> {
    pub paths: Vec<Vec<&'a Edge>>,
    pub truncated: bool,
}

struct Frame<'a> {
    edges: Vec<&'a Edge>,
    next_idx: usize,
}

impl GraphProjection {
    /// Finds up to `max_paths` shortest directed paths from `from` to `to` within `max_depth`.
    pub fn shortest_paths(
        &self,
        from: &NodeId,
        to: &NodeId,
        max_depth: usize,
        max_paths: usize,
        filter: &GraphFilter,
    ) -> Paths<'_> {
        let Some((from, from_node)) = self.nodes.get_key_value(from) else {
            return empty_paths(false);
        };
        let Some((to, to_node)) = self.nodes.get_key_value(to) else {
            return empty_paths(false);
        };
        if !filter.node(from_node) || !filter.node(to_node) {
            return empty_paths(false);
        }
        if from == to {
            return if max_paths == 0 {
                empty_paths(true)
            } else {
                Paths {
                    paths: vec![Vec::new()],
                    truncated: false,
                }
            };
        }
        let dist_from = self.forward_distances(from, to, max_depth, filter);
        let Some(&shortest) = dist_from.get(to) else {
            return empty_paths(false);
        };
        if max_paths == 0 {
            return empty_paths(true);
        }
        let on_dag = self.reverse_shortest_dag(to, &dist_from, filter);
        self.enumerate_shortest_paths(from, to, shortest, max_paths, &dist_from, &on_dag, filter)
    }

    fn forward_distances<'a>(
        &'a self,
        from: &'a NodeId,
        to: &NodeId,
        max_depth: usize,
        filter: &GraphFilter,
    ) -> BTreeMap<&'a NodeId, usize> {
        let mut dist = BTreeMap::from([(from, 0usize)]);
        let mut queue = VecDeque::from([from]);
        let mut target_depth = None;
        while let Some(current) = queue.pop_front() {
            let Some(&depth) = dist.get(current) else {
                continue;
            };
            if depth >= max_depth || target_depth.is_some_and(|limit| depth >= limit) {
                continue;
            }
            for (target, edge) in self.incident(current, false) {
                if !filter.edge(edge) || !self.eligible(target, filter) {
                    continue;
                }
                if !dist.contains_key(target) {
                    dist.insert(target, depth + 1);
                    if target == to {
                        target_depth = Some(depth + 1);
                    }
                    queue.push_back(target);
                }
            }
        }
        dist
    }

    fn reverse_shortest_dag<'a>(
        &'a self,
        to: &'a NodeId,
        dist_from: &BTreeMap<&'a NodeId, usize>,
        filter: &GraphFilter,
    ) -> BTreeSet<&'a NodeId> {
        let mut on_dag = BTreeSet::from([to]);
        let mut queue = VecDeque::from([to]);
        while let Some(current) = queue.pop_front() {
            let Some(&curr_dist) = dist_from.get(current) else {
                continue;
            };
            let Some(prev_dist) = curr_dist.checked_sub(1) else {
                continue;
            };
            for (source, edge) in self.incident(current, true) {
                if filter.edge(edge)
                    && dist_from.get(source).copied() == Some(prev_dist)
                    && on_dag.insert(source)
                {
                    queue.push_back(source);
                }
            }
        }
        on_dag
    }

    #[allow(clippy::too_many_arguments)]
    fn enumerate_shortest_paths<'a>(
        &'a self,
        from: &'a NodeId,
        to: &NodeId,
        shortest: usize,
        max_paths: usize,
        dist_from: &BTreeMap<&'a NodeId, usize>,
        on_dag: &BTreeSet<&'a NodeId>,
        filter: &GraphFilter,
    ) -> Paths<'a> {
        let mut paths = Vec::new();
        let mut current = Vec::with_capacity(shortest);
        let mut frames = vec![Frame {
            edges: self.dag_edges(from, dist_from, on_dag, filter),
            next_idx: 0,
        }];
        while let Some(top) = frames.last_mut() {
            let Some(&edge) = top.edges.get(top.next_idx) else {
                frames.pop();
                current.pop();
                continue;
            };
            top.next_idx += 1;
            current.push(edge);
            if &edge.target == to {
                if paths.len() >= max_paths {
                    return Paths {
                        paths,
                        truncated: true,
                    };
                }
                paths.push(current.clone());
                current.pop();
            } else {
                let edges = self.dag_edges(&edge.target, dist_from, on_dag, filter);
                frames.push(Frame { edges, next_idx: 0 });
            }
        }
        Paths {
            paths,
            truncated: false,
        }
    }

    fn dag_edges<'a>(
        &'a self,
        node: &NodeId,
        dist_from: &BTreeMap<&'a NodeId, usize>,
        on_dag: &BTreeSet<&'a NodeId>,
        filter: &GraphFilter,
    ) -> Vec<&'a Edge> {
        let Some(&depth) = dist_from.get(node) else {
            return Vec::new();
        };
        self.incident(node, false)
            .filter_map(|(target, edge)| {
                let valid = filter.edge(edge)
                    && on_dag.contains(target)
                    && dist_from.get(target).copied() == Some(depth + 1);
                valid.then_some(edge)
            })
            .collect()
    }
}

fn empty_paths<'a>(truncated: bool) -> Paths<'a> {
    Paths {
        paths: Vec::new(),
        truncated,
    }
}
