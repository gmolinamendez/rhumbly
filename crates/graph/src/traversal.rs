use crate::{GraphFilter, GraphProjection, Node, NodeId};
use std::collections::{BTreeSet, VecDeque};

/// Direction for bounded neighborhood expansion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Outbound,
    Inbound,
    Both,
}

/// One node visited during bounded neighborhood expansion.
#[derive(Debug, PartialEq, Eq)]
pub struct Neighbor<'a> {
    pub node: &'a Node,
    pub depth: usize,
}

/// Result of a bounded breadth-first neighborhood expansion.
#[derive(Debug, PartialEq, Eq)]
pub struct Neighborhood<'a> {
    pub nodes: Vec<Neighbor<'a>>,
    pub truncated: bool,
}

impl GraphProjection {
    /// Expands outward and/or inward from `start` in deterministic BFS order.
    pub fn neighborhood(
        &self,
        start: &NodeId,
        direction: Direction,
        max_depth: usize,
        max_nodes: usize,
        filter: &GraphFilter,
    ) -> Neighborhood<'_> {
        let Some(start_node) = self.nodes.get(start).filter(|node| filter.node(node)) else {
            return Neighborhood {
                nodes: Vec::new(),
                truncated: false,
            };
        };
        if max_nodes == 0 {
            return Neighborhood {
                nodes: Vec::new(),
                truncated: true,
            };
        }
        let mut nodes = vec![Neighbor {
            node: start_node,
            depth: 0,
        }];
        let mut visited = BTreeSet::from([start]);
        let mut queue = VecDeque::from([(start, 0usize)]);
        while let Some((current, depth)) = queue.pop_front() {
            if depth >= max_depth {
                continue;
            }
            for neighbor in self.step_neighbors(current, direction, filter) {
                if !visited.insert(neighbor) {
                    continue;
                }
                if nodes.len() >= max_nodes {
                    return Neighborhood {
                        nodes,
                        truncated: true,
                    };
                }
                if let Some(node) = self.nodes.get(neighbor) {
                    nodes.push(Neighbor {
                        node,
                        depth: depth + 1,
                    });
                    queue.push_back((neighbor, depth + 1));
                }
            }
        }
        Neighborhood {
            nodes,
            truncated: false,
        }
    }

    fn step_neighbors<'a>(
        &'a self,
        id: &NodeId,
        direction: Direction,
        filter: &GraphFilter,
    ) -> Vec<&'a NodeId> {
        let mut out = BTreeSet::new();
        if matches!(direction, Direction::Outbound | Direction::Both) {
            for (target, edge) in self.incident(id, false) {
                if filter.edge(edge) && self.eligible(target, filter) {
                    out.insert(target);
                }
            }
        }
        if matches!(direction, Direction::Inbound | Direction::Both) {
            for (source, edge) in self.incident(id, true) {
                if filter.edge(edge) && self.eligible(source, filter) {
                    out.insert(source);
                }
            }
        }
        out.into_iter().collect()
    }
}
