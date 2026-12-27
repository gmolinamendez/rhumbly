mod scc;

use crate::{GraphFilter, GraphProjection, NodeId};
use scc::SccIndex;
use std::collections::{BTreeMap, VecDeque};

const MAX_CYCLE_SEARCH_STEPS: usize = 65_536;

/// Bounded elementary cycle report.
#[derive(Debug, PartialEq, Eq)]
pub struct Cycles<'a> {
    pub cycles: Vec<Vec<&'a NodeId>>,
    pub truncated: bool,
}

struct SimpleGraph<'a> {
    ids: Vec<&'a NodeId>,
    adj: Vec<Vec<usize>>,
    self_loop: Vec<bool>,
}

struct CycleFrame {
    node: usize,
    next_idx: usize,
    found_cycle: bool,
    hit_depth_limit: bool,
}

impl GraphProjection {
    /// Finds up to `max_cycles` elementary directed cycles of length at most `max_cycle_len`.
    pub fn find_cycles(
        &self,
        max_cycles: usize,
        max_cycle_len: usize,
        filter: &GraphFilter,
    ) -> Cycles<'_> {
        if max_cycle_len == 0 {
            return Cycles {
                cycles: Vec::new(),
                truncated: false,
            };
        }
        let graph = SimpleGraph::build(self, filter);
        if graph.ids.is_empty() {
            return Cycles {
                cycles: Vec::new(),
                truncated: false,
            };
        }
        let scc_index = SccIndex::build(&graph.adj);
        let mut cycles = Vec::new();
        let mut truncated = false;
        let mut steps_left = MAX_CYCLE_SEARCH_STEPS;
        for s in 0..graph.ids.len() {
            if graph.self_loop[s] && !record_cycle(&mut cycles, vec![graph.ids[s]], max_cycles) {
                truncated = true;
                break;
            }
            if max_cycle_len < 2 {
                continue;
            }
            let scc = scc_index.scc_id[s];
            if scc_index.sccs[scc].len() < 2 {
                continue;
            }
            if !search_scc_cycles(
                &graph,
                &scc_index,
                scc,
                scc_index.local_idx[s],
                max_cycles,
                max_cycle_len,
                &mut steps_left,
                &mut cycles,
            ) {
                truncated = true;
                break;
            }
        }
        Cycles { cycles, truncated }
    }
}

impl<'a> SimpleGraph<'a> {
    fn build(projection: &'a GraphProjection, filter: &GraphFilter) -> Self {
        let mut ids = Vec::new();
        let mut index_of = BTreeMap::new();
        for (id, node) in projection.nodes() {
            if filter.node(node) {
                index_of.insert(id, ids.len());
                ids.push(id);
            }
        }
        let n = ids.len();
        let mut adj = vec![Vec::new(); n];
        let mut self_loop = vec![false; n];
        for (u, &id) in ids.iter().enumerate() {
            for (target, edge) in projection.incident(id, false) {
                if !filter.edge(edge) {
                    continue;
                }
                let Some(&v) = index_of.get(target) else {
                    continue;
                };
                if u == v {
                    self_loop[u] = true;
                } else {
                    adj[u].push(v);
                }
            }
            adj[u].sort_unstable();
            adj[u].dedup();
        }
        Self {
            ids,
            adj,
            self_loop,
        }
    }
}

struct SearchWorkspace {
    blocked: Vec<bool>,
    on_stack: Vec<bool>,
    deps: Vec<Vec<usize>>,
    stack: Vec<usize>,
    frames: Vec<CycleFrame>,
}

impl SearchWorkspace {
    fn new(size: usize, start: usize) -> Self {
        let mut blocked = vec![false; size];
        let mut on_stack = vec![false; size];
        blocked[start] = true;
        on_stack[start] = true;
        Self {
            blocked,
            on_stack,
            deps: vec![Vec::new(); size],
            stack: vec![start],
            frames: vec![CycleFrame {
                node: start,
                next_idx: 0,
                found_cycle: false,
                hit_depth_limit: false,
            }],
        }
    }

    fn push_node(&mut self, node: usize) {
        self.on_stack[node] = true;
        self.blocked[node] = true;
        self.stack.push(node);
        self.frames.push(CycleFrame {
            node,
            next_idx: 0,
            found_cycle: false,
            hit_depth_limit: false,
        });
    }

    fn finish_frame(&mut self, frame: CycleFrame, adj: &[Vec<usize>], ls: usize, dist: &[usize]) {
        self.stack.pop();
        self.on_stack[frame.node] = false;
        if frame.found_cycle || frame.hit_depth_limit {
            unblock(frame.node, &mut self.blocked, &mut self.deps);
        } else {
            for &w in &adj[frame.node] {
                if w > ls && dist[w] != usize::MAX {
                    self.deps[w].push(frame.node);
                }
            }
        }
        if let Some(parent) = self.frames.last_mut() {
            parent.found_cycle |= frame.found_cycle;
            parent.hit_depth_limit |= frame.hit_depth_limit;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn search_scc_cycles<'a>(
    graph: &SimpleGraph<'a>,
    scc_index: &SccIndex,
    scc: usize,
    ls: usize,
    max_cycles: usize,
    max_cycle_len: usize,
    steps_left: &mut usize,
    cycles: &mut Vec<Vec<&'a NodeId>>,
) -> bool {
    let members = &scc_index.sccs[scc];
    let adj = &scc_index.scc_adj[scc];
    let Some(dist) = reverse_distances(
        &scc_index.scc_rev_adj[scc],
        ls,
        max_cycle_len - 1,
        steps_left,
    ) else {
        return false;
    };
    if !adj[ls]
        .iter()
        .any(|&lw| lw > ls && dist[lw] < max_cycle_len)
    {
        return true;
    }
    let mut ws = SearchWorkspace::new(members.len(), ls);
    loop {
        if *steps_left == 0 {
            return false;
        }
        *steps_left -= 1;
        let depth = ws.frames.len();
        let Some(top) = ws.frames.last_mut() else {
            break;
        };
        let u = top.node;
        let Some(&w) = adj[u].get(top.next_idx) else {
            if let Some(frame) = ws.frames.pop() {
                ws.finish_frame(frame, adj, ls, &dist);
            }
            continue;
        };
        top.next_idx += 1;
        if w == ls {
            let cycle = ws.stack.iter().map(|&lv| graph.ids[members[lv]]).collect();
            if !record_cycle(cycles, cycle, max_cycles) {
                return false;
            }
            top.found_cycle = true;
        } else if w > ls && depth == max_cycle_len {
            top.hit_depth_limit = true;
        } else if w > ls && !ws.on_stack[w] && dist[w] != usize::MAX {
            if depth + dist[w] > max_cycle_len {
                top.hit_depth_limit = true;
            } else if !ws.blocked[w] {
                ws.push_node(w);
            }
        }
    }
    true
}

fn reverse_distances(
    rev_adj: &[Vec<usize>],
    start: usize,
    max_steps: usize,
    steps_left: &mut usize,
) -> Option<Vec<usize>> {
    let mut dist = vec![usize::MAX; rev_adj.len()];
    dist[start] = 0;
    let mut queue = VecDeque::from([start]);
    while let Some(u) = queue.pop_front() {
        if *steps_left == 0 {
            return None;
        }
        *steps_left -= 1;
        let d = dist[u];
        if d >= max_steps {
            continue;
        }
        for &prev in &rev_adj[u] {
            if prev > start && dist[prev] == usize::MAX {
                dist[prev] = d + 1;
                queue.push_back(prev);
            }
        }
    }
    Some(dist)
}

fn unblock(start: usize, blocked: &mut [bool], deps: &mut [Vec<usize>]) {
    let mut work = vec![start];
    while let Some(u) = work.pop() {
        if !blocked[u] {
            continue;
        }
        blocked[u] = false;
        for dep in std::mem::take(&mut deps[u]) {
            if blocked[dep] {
                work.push(dep);
            }
        }
    }
}

fn record_cycle<'a>(
    cycles: &mut Vec<Vec<&'a NodeId>>,
    cycle: Vec<&'a NodeId>,
    max_cycles: usize,
) -> bool {
    if cycles.len() >= max_cycles {
        return false;
    }
    cycles.push(cycle);
    true
}
