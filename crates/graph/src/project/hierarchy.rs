use super::nodes::{LookupIndex, SymbolEntry};
use crate::{Edge, EdgeKind, Evidence, GraphBuilder, GraphError, GraphLimits, NodeId};
use rhumbly_adapters::{ExtractLimits, PhpBase, PhpBaseClauses};
use rhumbly_core::{ByteRange, Certainty, Language, SymbolKind};
use rhumbly_store::CallSnapshot;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct BaseLinks<'a> {
    links: BTreeMap<&'a NodeId, Vec<BaseLink<'a>>>,
    declarations: BTreeMap<&'a NodeId, &'a SymbolEntry>,
    sources: BTreeMap<&'a NodeId, &'a SymbolEntry>,
    capped: bool,
}

struct BaseLink<'a> {
    target: &'a SymbolEntry,
    kind: EdgeKind,
    range: ByteRange,
}

pub(super) fn collect_php_clauses(
    source: &[u8],
    symbols: &[&SymbolEntry],
    clauses: &mut BTreeMap<NodeId, Vec<PhpBase>>,
) {
    let declarations = symbols
        .iter()
        .filter(|entry| SymbolKind::BASE_TYPES.contains(&entry.kind));
    let mut declarations = declarations.peekable();
    if declarations.peek().is_none() {
        return;
    }
    let Ok(parsed) = PhpBaseClauses::parse(source, ExtractLimits::default().timeout) else {
        return;
    };
    for entry in declarations {
        if let Some(range) = entry.range
            && let Ok(bases) = parsed.for_declaration(range)
            && !bases.is_empty()
        {
            clauses.insert(entry.id.clone(), bases);
        }
    }
}

impl<'a> BaseLinks<'a> {
    pub(super) fn read(
        snapshot: &CallSnapshot<'_>,
        symbols: &'a [SymbolEntry],
        lookup: &LookupIndex,
        limits: GraphLimits,
        php_clauses: &BTreeMap<NodeId, Vec<PhpBase>>,
    ) -> Result<Self, GraphError> {
        let declarations: BTreeMap<_, _> = symbols
            .iter()
            .filter(|entry| SymbolKind::BASE_TYPES.contains(&entry.kind))
            .map(|entry| (&entry.id, entry))
            .collect();
        let sources: BTreeMap<_, _> = symbols
            .iter()
            .filter(|entry| {
                SymbolKind::BASE_TYPES.contains(&entry.kind)
                    || entry.language == Language::Rust && entry.kind == SymbolKind::Impl
            })
            .map(|entry| (&entry.id, entry))
            .collect();
        let mut result = Self {
            declarations,
            sources,
            ..Self::default()
        };
        let mut remaining = limits.max_edges;
        for (&id, entry) in &result.sources {
            let Some(range) = entry.range else {
                continue;
            };
            let mut seen = BTreeSet::new();
            for base in snapshot.type_bases(entry.extraction_id, entry.ordinal)? {
                let (written_kind, range) = if entry.language == Language::Php {
                    let Some(clause) = php_clauses
                        .get(id)
                        .into_iter()
                        .flatten()
                        .find(|clause| clause.name.eq_ignore_ascii_case(&base))
                    else {
                        continue;
                    };
                    (
                        Some(if clause.implements {
                            EdgeKind::Implements
                        } else {
                            EdgeKind::Extends
                        }),
                        clause.range,
                    )
                } else {
                    (None, range)
                };
                for target in lookup.match_base(entry.language, &base) {
                    let Some(&target) = result.declarations.get(target) else {
                        continue;
                    };
                    let Some(kind) = base_kind(entry.kind, target.kind) else {
                        continue;
                    };
                    if &target.id == id
                        || written_kind.is_some_and(|written| written != kind)
                        || !seen.insert(&target.id)
                    {
                        continue;
                    }
                    if remaining == 0 {
                        result.capped = true;
                        return Ok(result);
                    }
                    result.links.entry(id).or_default().push(BaseLink {
                        target,
                        kind,
                        range,
                    });
                    remaining -= 1;
                }
            }
        }
        Ok(result)
    }

    pub(super) fn inherited<'result>(
        &self,
        roots: Vec<&NodeId>,
        mut matches: impl FnMut(&str) -> Vec<&'result SymbolEntry>,
    ) -> Vec<&'result SymbolEntry> {
        const MAX_DEPTH: usize = 8;
        const MAX_TYPES: usize = 64;
        if self.capped || roots.len() != 1 {
            return Vec::new();
        }
        let mut level: Vec<_> = roots.into_iter().cloned().collect();
        let mut seen: BTreeSet<_> = level.iter().cloned().collect();
        for _ in 0..MAX_DEPTH {
            let mut next = Vec::new();
            let mut found = BTreeMap::new();
            for id in level {
                for link in self.links.get(&id).into_iter().flatten() {
                    let base = link.target;
                    if !seen.insert(base.id.clone()) {
                        continue;
                    }
                    if seen.len() > MAX_TYPES {
                        return Vec::new();
                    }
                    next.push(base.id.clone());
                    found.extend(
                        matches(&base.qualified_name)
                            .into_iter()
                            .map(|sym| (sym.id.clone(), sym)),
                    );
                }
            }
            if !found.is_empty() || next.is_empty() {
                return found.into_values().collect();
            }
            level = next;
        }
        Vec::new()
    }

    pub(super) fn project(&self, builder: &mut GraphBuilder) -> Result<(), GraphError> {
        if builder.edges_truncated() {
            return Ok(());
        }
        for (&id, bases) in &self.links {
            let Some(entry) = self.sources.get(id) else {
                continue;
            };
            for link in bases {
                if !builder.try_add_edge(Edge {
                    source: id.clone(),
                    target: link.target.id.clone(),
                    kind: link.kind,
                    certainty: Certainty::Candidate,
                    evidence: vec![Evidence {
                        path: entry.path.clone(),
                        file_hash: entry.file_hash,
                        byte_range: link.range,
                        extractor: entry.extractor.clone(),
                        certainty: Certainty::Candidate,
                    }],
                    build_context: None,
                })? {
                    return Ok(());
                }
            }
        }
        if self.capped {
            builder.mark_edges_truncated();
        }
        Ok(())
    }
}

fn base_kind(source: SymbolKind, target: SymbolKind) -> Option<EdgeKind> {
    use SymbolKind::{Class, Enum, Impl, Interface, Record, Struct, Trait};
    match (source, target) {
        (Class | Record, Class | Record) | (Interface, Interface) => Some(EdgeKind::Extends),
        (Class | Enum | Record | Struct, Interface) => Some(EdgeKind::Implements),
        (Impl, Trait) => Some(EdgeKind::Implements),
        _ => None,
    }
}
