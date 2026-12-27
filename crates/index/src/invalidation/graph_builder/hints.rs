use super::SymbolIndex;
use crate::InvalidationGraph;
use rhumbly_core::{Language, RelativePath, SymbolKind, split_arity, split_global};
use rhumbly_store::FileSymbolFact;
use std::collections::BTreeSet;

pub(super) fn link_rust_module(sym: &FileSymbolFact, graph: &mut InvalidationGraph) -> bool {
    if sym.language != Language::Rust || sym.kind != SymbolKind::Module {
        return true;
    }
    let dir = parent_dir(&sym.path);
    let stem = file_module_stem(&sym.path);
    let mut candidates = vec![
        join_rel(dir, &format!("{}.rs", sym.name)),
        join_rel(dir, &format!("{}/mod.rs", sym.name)),
    ];
    if let Some(stem) = stem.filter(|s| !matches!(s.as_str(), "lib" | "main" | "mod")) {
        candidates.push(join_rel(dir, &format!("{stem}/{}.rs", sym.name)));
        candidates.push(join_rel(dir, &format!("{stem}/{}/mod.rs", sym.name)));
    }
    for candidate in candidates.into_iter().flatten() {
        if graph.files().contains(&candidate) && !graph.add_edge(candidate, sym.path.clone()) {
            return false;
        }
    }
    true
}

pub(super) fn link_qualifier(
    language: Language,
    qualifier: &str,
    dependent: &RelativePath,
    index: &SymbolIndex,
    graph: &mut InvalidationGraph,
) -> bool {
    for segment in qualifier.split('.') {
        if !link_type_hint(language, segment, None, dependent, index, graph) {
            return false;
        }
        if let Some(providers) = index.stems.get(segment)
            && !link_providers(providers, dependent, graph)
        {
            return false;
        }
    }
    true
}

pub(super) fn link_type_hint(
    language: Language,
    hint: &str,
    expected_arity: Option<u8>,
    dependent: &RelativePath,
    index: &SymbolIndex,
    graph: &mut InvalidationGraph,
) -> bool {
    let (unqualified, _) = split_global(hint);
    let (bare, hint_arity) = split_arity(unqualified);
    let wanted_arity = expected_arity.or(hint_arity);
    let key = (language, symbol_name_key(language, bare));
    let Some(candidates) = index.types_by_name.get(&key) else {
        return true;
    };
    for (provider, decl_arity) in candidates {
        if wanted_arity.is_some() && decl_arity.is_some() && wanted_arity != *decl_arity {
            continue;
        }
        if !graph.add_edge(provider.clone(), dependent.clone()) {
            return false;
        }
    }
    true
}

pub(super) fn link_providers(
    providers: &BTreeSet<RelativePath>,
    dependent: &RelativePath,
    graph: &mut InvalidationGraph,
) -> bool {
    for provider in providers {
        if !graph.add_edge(provider.clone(), dependent.clone()) {
            return false;
        }
    }
    true
}

pub(super) fn is_type_declaration(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Class
            | SymbolKind::Struct
            | SymbolKind::Record
            | SymbolKind::Interface
            | SymbolKind::Trait
            | SymbolKind::Enum
            | SymbolKind::Union
            | SymbolKind::Delegate
            | SymbolKind::TypeAlias
    )
}

pub(super) fn symbol_name_key(language: Language, name: &str) -> String {
    if language == Language::Php {
        name.to_ascii_lowercase()
    } else {
        name.to_owned()
    }
}

pub(super) fn parent_dir(path: &RelativePath) -> &str {
    path.as_str().rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn join_rel(dir: &str, tail: &str) -> Option<RelativePath> {
    let raw = if dir.is_empty() {
        tail.to_owned()
    } else {
        format!("{dir}/{tail}")
    };
    RelativePath::new(raw).ok()
}

pub(super) fn file_module_stem(path: &RelativePath) -> Option<String> {
    let raw = path.as_str();
    let (dir, file_name) = raw.rsplit_once('/').map_or(("", raw), |(d, f)| (d, f));
    if file_name == "mod.rs" {
        return dir
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }
    file_name
        .rsplit_once('.')
        .map(|(stem, _)| stem.to_owned())
        .filter(|stem| !stem.is_empty())
}
