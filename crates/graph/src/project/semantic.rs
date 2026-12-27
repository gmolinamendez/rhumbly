use super::dependencies::DependencyTrees;
use super::nodes::{SymbolEntry, file_node_id};
use crate::{Edge, EdgeKind, Evidence, GraphBuilder, GraphError, GraphLimits, NodeId};
use rhumbly_core::{ByteRange, Certainty, ContentHash, RelativePath};
use rhumbly_store::{CallSnapshot, FileRecord, SemanticEdgeKind, StoredSemanticEdge};
use std::collections::BTreeMap;

pub(super) struct VerifiedCall {
    pub(super) source: NodeId,
    pub(super) target: NodeId,
    pub(super) evidence: Evidence,
}

pub(super) fn project_semantic_edges(
    snapshot: &CallSnapshot<'_>,
    dependencies: &DependencyTrees,
    symbols: &[SymbolEntry],
    limits: GraphLimits,
    builder: &mut GraphBuilder,
) -> Result<Vec<VerifiedCall>, GraphError> {
    if builder.edges_truncated() || limits.max_edges == 0 {
        if limits.max_edges == 0 {
            // Do not eagerly mark truncated if there are no semantic edges.
        }
        return Ok(Vec::new());
    }
    let files_by_hash = index_files_by_hash(&snapshot.files, dependencies);
    if files_by_hash.is_empty() {
        return Ok(Vec::new());
    }
    let symbols_by_path = index_symbols_by_path(symbols);
    let cap = limits.max_edges.saturating_add(1);
    let mut verified_calls = Vec::new();
    for (&source_hash, source_files) in &files_by_hash {
        let edges = snapshot.semantic_edges_from_source(source_hash, 0, i64::MAX as u64, cap)?;
        let scan_capped = edges.len() > limits.max_edges;
        for edge in edges {
            if !add_edge(
                &edge,
                source_hash,
                source_files,
                &files_by_hash,
                &symbols_by_path,
                builder,
                &mut verified_calls,
            )? {
                return Ok(verified_calls);
            }
        }
        if scan_capped {
            builder.mark_edges_truncated();
            return Ok(verified_calls);
        }
    }
    Ok(verified_calls)
}

#[allow(clippy::too_many_arguments)]
fn add_edge(
    edge: &StoredSemanticEdge,
    source_hash: [u8; 32],
    source_files: &[&FileRecord],
    files_by_hash: &BTreeMap<[u8; 32], Vec<&FileRecord>>,
    symbols_by_path: &BTreeMap<RelativePath, Vec<&SymbolEntry>>,
    builder: &mut GraphBuilder,
    verified_calls: &mut Vec<VerifiedCall>,
) -> Result<bool, GraphError> {
    let expected_certainty = match edge.kind {
        SemanticEdgeKind::Implementation => {
            matches!(
                edge.certainty,
                Certainty::Candidate | Certainty::VerifiedStatic
            )
        }
        SemanticEdgeKind::Call | SemanticEdgeKind::Reference | SemanticEdgeKind::TypeDefinition => {
            edge.certainty == Certainty::VerifiedStatic
        }
    };
    if !expected_certainty || edge.source_file_hash != source_hash {
        return Ok(true);
    }
    let (Some(target_hash), Some(target_start), Some(target_end)) =
        (edge.target_file_hash, edge.target_start, edge.target_end)
    else {
        return Ok(true);
    };
    if target_start > target_end {
        return Ok(true);
    }
    let Some(target_files) = files_by_hash.get(&target_hash) else {
        return Ok(true);
    };
    let Ok(source_range) = ByteRange::new(edge.source_start, edge.source_end) else {
        return Ok(true);
    };
    for source_file in source_files {
        let source_id = resolve_source_id(source_file, source_range, symbols_by_path, builder)?;
        let Some(source_id) = source_id else {
            continue;
        };
        for target_file in target_files {
            let Some(target_sym) =
                resolve_target_symbol(target_file, target_start, target_end, symbols_by_path)
            else {
                continue;
            };
            if !builder.contains_node(&target_sym.id) {
                continue;
            }
            let kind = edge_kind(edge.kind);
            let evidence = Evidence {
                path: source_file.path.clone(),
                file_hash: ContentHash::new(source_hash),
                byte_range: source_range,
                extractor: edge.extractor.clone(),
                certainty: edge.certainty,
            };
            if !builder.try_add_edge(Edge {
                source: source_id.clone(),
                target: target_sym.id.clone(),
                kind,
                certainty: edge.certainty,
                evidence: vec![evidence.clone()],
                build_context: None,
            })? {
                return Ok(false);
            }
            if kind == EdgeKind::Calls && edge.certainty == Certainty::VerifiedStatic {
                verified_calls.push(VerifiedCall {
                    source: source_id.clone(),
                    target: target_sym.id.clone(),
                    evidence,
                });
            }
        }
    }
    Ok(true)
}

fn edge_kind(kind: SemanticEdgeKind) -> EdgeKind {
    match kind {
        SemanticEdgeKind::Call => EdgeKind::Calls,
        SemanticEdgeKind::Reference | SemanticEdgeKind::TypeDefinition => EdgeKind::References,
        SemanticEdgeKind::Implementation => EdgeKind::Implements,
    }
}

fn index_files_by_hash<'a>(
    files: &'a [FileRecord],
    dependencies: &DependencyTrees,
) -> BTreeMap<[u8; 32], Vec<&'a FileRecord>> {
    let mut map = BTreeMap::<[u8; 32], Vec<&FileRecord>>::new();
    for file in files
        .iter()
        .filter(|file| dependencies.includes(&file.path))
    {
        if let Some(hash) = file.content_hash {
            map.entry(*hash.as_bytes()).or_default().push(file);
        }
    }
    map
}

fn index_symbols_by_path(symbols: &[SymbolEntry]) -> BTreeMap<RelativePath, Vec<&SymbolEntry>> {
    let mut map = BTreeMap::<RelativePath, Vec<&SymbolEntry>>::new();
    for sym in symbols {
        map.entry(sym.path.clone()).or_default().push(sym);
    }
    map
}

fn resolve_source_id(
    file: &FileRecord,
    source_range: ByteRange,
    symbols_by_path: &BTreeMap<RelativePath, Vec<&SymbolEntry>>,
    builder: &GraphBuilder,
) -> Result<Option<NodeId>, GraphError> {
    if let Some(syms) = symbols_by_path.get(&file.path)
        && let Some(sym) = syms
            .iter()
            .filter_map(|sym| {
                let range = sym.range?;
                (range.start() <= source_range.start() && source_range.end() <= range.end())
                    .then_some((range.len(), sym.ordinal, *sym))
            })
            .min_by_key(|(len, ordinal, _)| (*len, *ordinal))
            .map(|(_, _, sym)| sym)
        && builder.contains_node(&sym.id)
    {
        return Ok(Some(sym.id.clone()));
    }
    let file_id = file_node_id(&file.path)?;
    Ok(builder.contains_node(&file_id).then_some(file_id))
}

fn resolve_target_symbol<'a>(
    file: &FileRecord,
    target_start: u64,
    target_end: u64,
    symbols_by_path: &'a BTreeMap<RelativePath, Vec<&'a SymbolEntry>>,
) -> Option<&'a SymbolEntry> {
    let syms = symbols_by_path.get(&file.path)?;
    syms.iter()
        .filter_map(|sym| {
            let range = sym.range?;
            let name_range = sym.name_range.unwrap_or(range);
            let matches = range.start() <= target_start
                && target_end <= range.end()
                && target_start < name_range.end()
                && name_range.start() < target_end;
            matches.then_some((range.len(), sym.ordinal, *sym))
        })
        .min_by_key(|(len, ordinal, _)| (*len, *ordinal))
        .map(|(_, _, sym)| sym)
}
