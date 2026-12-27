mod hints;

use super::{InvalidationGraph, InvalidationLimits, is_build_input};
use hints::{
    file_module_stem, is_type_declaration, link_providers, link_qualifier, link_rust_module,
    link_type_hint, parent_dir, symbol_name_key,
};
use rhumbly_core::{ANY_EXTENSION_RECEIVER, Language, ReceiverPath, RelativePath, SymbolKind};
use rhumbly_store::{FileSymbolFact, InvalidationSnapshot};
use std::collections::{BTreeMap, BTreeSet};

type DefKey = (Language, String);
type TypeKey = (Language, String);
type GroupKey = (Language, &'static str, Option<String>, String);

struct SymbolIndex {
    defs_by_name: BTreeMap<DefKey, BTreeSet<RelativePath>>,
    types_by_name: BTreeMap<TypeKey, Vec<(RelativePath, Option<u8>)>>,
    type_groups: BTreeMap<GroupKey, BTreeSet<RelativePath>>,
    stems: BTreeMap<String, BTreeSet<RelativePath>>,
}

/// Builds a bounded reverse-dependency DAG from a pinned [`InvalidationSnapshot`].
pub fn build_graph_from_snapshot(
    snapshot: &InvalidationSnapshot,
    limits: &InvalidationLimits,
) -> InvalidationGraph {
    let mut graph = InvalidationGraph::new(*limits);
    if snapshot.files_truncated || snapshot.facts_truncated {
        graph.mark_truncated();
        return graph;
    }
    for path in &snapshot.files {
        if !graph.add_file(path.clone()) {
            return graph;
        }
    }
    let index = SymbolIndex::build(snapshot);
    if !add_manifest_edges(snapshot, &mut graph) {
        return graph;
    }
    if !add_reference_edges(snapshot, &index, &mut graph) {
        return graph;
    }
    let _ = add_symbol_edges(snapshot, &index, &mut graph);
    graph
}

impl SymbolIndex {
    fn build(snapshot: &InvalidationSnapshot) -> Self {
        let mut index = Self {
            defs_by_name: BTreeMap::new(),
            types_by_name: BTreeMap::new(),
            type_groups: BTreeMap::new(),
            stems: BTreeMap::new(),
        };
        for path in &snapshot.files {
            if let Some(stem) = file_module_stem(path) {
                index.stems.entry(stem).or_default().insert(path.clone());
            }
        }
        for sym in &snapshot.symbols {
            index.insert_symbol(sym);
        }
        index
    }

    fn insert_symbol(&mut self, sym: &FileSymbolFact) {
        let key = symbol_name_key(sym.language, &sym.name);
        self.defs_by_name
            .entry((sym.language, key.clone()))
            .or_default()
            .insert(sym.path.clone());
        if is_type_declaration(sym.kind) {
            self.types_by_name
                .entry((sym.language, key))
                .or_default()
                .push((sym.path.clone(), sym.type_arity));
            let group_key = (
                sym.language,
                sym.kind.as_str(),
                sym.container.clone(),
                symbol_name_key(sym.language, &sym.name),
            );
            self.type_groups
                .entry(group_key)
                .or_default()
                .insert(sym.path.clone());
        }
    }
}

fn add_manifest_edges(snapshot: &InvalidationSnapshot, graph: &mut InvalidationGraph) -> bool {
    let mut manifests_by_dir: BTreeMap<&str, Vec<&RelativePath>> = BTreeMap::new();
    for path in &snapshot.files {
        if is_build_input(path) {
            manifests_by_dir
                .entry(parent_dir(path))
                .or_default()
                .push(path);
        }
    }
    if manifests_by_dir.is_empty() {
        return true;
    }
    for file in &snapshot.files {
        if !link_ancestor_manifests(file, &manifests_by_dir, graph) {
            return false;
        }
    }
    true
}

fn link_ancestor_manifests(
    file: &RelativePath,
    manifests_by_dir: &BTreeMap<&str, Vec<&RelativePath>>,
    graph: &mut InvalidationGraph,
) -> bool {
    let mut dir = parent_dir(file);
    loop {
        if let Some(manifests) = manifests_by_dir.get(dir) {
            for &manifest in manifests {
                if manifest != file && !graph.add_edge(manifest.clone(), file.clone()) {
                    return false;
                }
            }
        }
        if dir.is_empty() {
            return true;
        }
        dir = dir.rsplit_once('/').map_or("", |(parent, _)| parent);
    }
}

fn add_reference_edges(
    snapshot: &InvalidationSnapshot,
    index: &SymbolIndex,
    graph: &mut InvalidationGraph,
) -> bool {
    snapshot
        .references
        .iter()
        .all(|reference| add_one_reference_edges(reference, index, graph))
}

fn add_one_reference_edges(
    reference: &rhumbly_store::FileReferenceFact,
    index: &SymbolIndex,
    graph: &mut InvalidationGraph,
) -> bool {
    let name_key = (
        reference.language,
        symbol_name_key(reference.language, &reference.name),
    );
    if let Some(providers) = index.defs_by_name.get(&name_key)
        && !link_providers(providers, &reference.path, graph)
    {
        return false;
    }
    if let Some(hint) = &reference.receiver_type
        && !link_type_hint(
            reference.language,
            hint,
            None,
            &reference.path,
            index,
            graph,
        )
    {
        return false;
    }
    if let Some(class) = &reference.receiver_class
        && !link_type_hint(
            reference.language,
            class,
            None,
            &reference.path,
            index,
            graph,
        )
    {
        return false;
    }
    if let Some(raw_path) = &reference.receiver_path
        && let Some(parsed) = ReceiverPath::parse(raw_path)
        && !link_type_hint(
            reference.language,
            parsed.head.name(),
            parsed.head_arity,
            &reference.path,
            index,
            graph,
        )
    {
        return false;
    }
    if let Some(qualifier) = &reference.qualifier
        && !link_qualifier(reference.language, qualifier, &reference.path, index, graph)
    {
        return false;
    }
    true
}

fn add_symbol_edges(
    snapshot: &InvalidationSnapshot,
    index: &SymbolIndex,
    graph: &mut InvalidationGraph,
) -> bool {
    for sym in &snapshot.symbols {
        for base in &sym.bases {
            if !link_type_hint(sym.language, base, None, &sym.path, index, graph) {
                return false;
            }
        }
        if let Some(vt) = &sym.value_type
            && !link_type_hint(sym.language, vt, None, &sym.path, index, graph)
        {
            return false;
        }
        if let Some(er) = sym
            .extension_receiver
            .as_deref()
            .filter(|er| *er != ANY_EXTENSION_RECEIVER)
            && !link_type_hint(sym.language, er, None, &sym.path, index, graph)
        {
            return false;
        }
        if sym.kind == SymbolKind::Impl
            && !link_type_hint(sym.language, &sym.name, None, &sym.path, index, graph)
        {
            return false;
        }
        if !link_partial_type(sym, index, graph) || !link_rust_module(sym, graph) {
            return false;
        }
    }
    true
}

fn link_partial_type(
    sym: &FileSymbolFact,
    index: &SymbolIndex,
    graph: &mut InvalidationGraph,
) -> bool {
    if !is_type_declaration(sym.kind) {
        return true;
    }
    let key = (
        sym.language,
        sym.kind.as_str(),
        sym.container.clone(),
        symbol_name_key(sym.language, &sym.name),
    );
    if let Some(peers) = index.type_groups.get(&key) {
        return link_providers(peers, &sym.path, graph);
    }
    true
}
