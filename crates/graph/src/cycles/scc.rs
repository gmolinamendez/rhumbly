pub(super) struct SccIndex {
    pub(super) scc_id: Vec<usize>,
    pub(super) local_idx: Vec<usize>,
    pub(super) sccs: Vec<Vec<usize>>,
    pub(super) scc_adj: Vec<Vec<Vec<usize>>>,
    pub(super) scc_rev_adj: Vec<Vec<Vec<usize>>>,
}

impl SccIndex {
    pub(super) fn build(adj: &[Vec<usize>]) -> Self {
        let sccs = tarjan_sccs(adj);
        let n = adj.len();
        let mut scc_id = vec![0; n];
        let mut local_idx = vec![0; n];
        for (id, members) in sccs.iter().enumerate() {
            for (pos, &v) in members.iter().enumerate() {
                scc_id[v] = id;
                local_idx[v] = pos;
            }
        }
        let mut scc_adj = Vec::with_capacity(sccs.len());
        let mut scc_rev_adj = Vec::with_capacity(sccs.len());
        for (id, members) in sccs.iter().enumerate() {
            let (fwd, rev) = build_scc_edges(id, members, adj, &scc_id, &local_idx);
            scc_adj.push(fwd);
            scc_rev_adj.push(rev);
        }
        Self {
            scc_id,
            local_idx,
            sccs,
            scc_adj,
            scc_rev_adj,
        }
    }
}

fn build_scc_edges(
    id: usize,
    members: &[usize],
    adj: &[Vec<usize>],
    scc_id: &[usize],
    local_idx: &[usize],
) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    let m = members.len();
    let mut fwd = vec![Vec::new(); m];
    let mut rev = vec![Vec::new(); m];
    if m < 2 {
        return (fwd, rev);
    }
    for (lu, &u) in members.iter().enumerate() {
        for &v in &adj[u] {
            if scc_id[v] == id {
                let lv = local_idx[v];
                fwd[lu].push(lv);
                rev[lv].push(lu);
            }
        }
        fwd[lu].sort_unstable();
    }
    (fwd, rev)
}

struct TarjanState {
    next_index: usize,
    indices: Vec<usize>,
    lowlink: Vec<usize>,
    on_stack: Vec<bool>,
    stack: Vec<usize>,
    dfs: Vec<(usize, usize)>,
    sccs: Vec<Vec<usize>>,
}

impl TarjanState {
    fn new(n: usize) -> Self {
        Self {
            next_index: 0,
            indices: vec![usize::MAX; n],
            lowlink: vec![0; n],
            on_stack: vec![false; n],
            stack: Vec::new(),
            dfs: Vec::new(),
            sccs: Vec::new(),
        }
    }

    fn push(&mut self, node: usize) {
        self.indices[node] = self.next_index;
        self.lowlink[node] = self.next_index;
        self.next_index += 1;
        self.on_stack[node] = true;
        self.stack.push(node);
        self.dfs.push((node, 0));
    }

    fn pop_component(&mut self, root: usize) {
        let mut members = Vec::new();
        while let Some(v) = self.stack.pop() {
            self.on_stack[v] = false;
            members.push(v);
            if v == root {
                break;
            }
        }
        members.sort_unstable();
        self.sccs.push(members);
    }
}

fn tarjan_sccs(adj: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut state = TarjanState::new(adj.len());
    for start in 0..adj.len() {
        if state.indices[start] != usize::MAX {
            continue;
        }
        state.push(start);
        while let Some(&mut (u, ref mut next)) = state.dfs.last_mut() {
            if let Some(&w) = adj[u].get(*next) {
                *next += 1;
                if state.indices[w] == usize::MAX {
                    state.push(w);
                } else if state.on_stack[w] {
                    state.lowlink[u] = state.lowlink[u].min(state.indices[w]);
                }
            } else {
                state.dfs.pop();
                if let Some(&(parent, _)) = state.dfs.last() {
                    state.lowlink[parent] = state.lowlink[parent].min(state.lowlink[u]);
                }
                if state.lowlink[u] == state.indices[u] {
                    state.pop_component(u);
                }
            }
        }
    }
    state.sccs
}
