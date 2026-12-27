use super::{GraphQuery, Provenance, RangeDto};
use rhumbly_core::{
    Certainty, ContentHash, Language, ReferenceKind, RelativePath, SymbolKind, language_for_path,
};
use rhumbly_index::FileState;
use rhumbly_store::{CallDefinition, CallSnapshot, StoreError, StoredReference, SymbolQuery};
use std::collections::{BTreeMap, BTreeSet};

const MAX_SCAN_FILES: usize = 10_000;
const MAX_DEFS_PER_FILE: usize = 1_000;
const MAX_REFS_PER_FILE: usize = 2_000;
const MAX_TARGETS_PER_CALL: usize = 20;

const INVOCABLE_KINDS: &[SymbolKind] = &[
    SymbolKind::Function,
    SymbolKind::Method,
    SymbolKind::Constructor,
    SymbolKind::Macro,
    SymbolKind::Delegate,
    SymbolKind::Class,
    SymbolKind::Struct,
    SymbolKind::Record,
];

pub(super) struct CollectedFile {
    pub(super) path: RelativePath,
    pub(super) file_hash: Option<ContentHash>,
    pub(super) language: Option<Language>,
    pub(super) definitions: Vec<CallDefinition>,
    pub(super) reference_count: usize,
}

#[derive(Clone)]
pub(super) struct RawEdge {
    pub(super) source_id: String,
    pub(super) source_path: RelativePath,
    pub(super) target_id: String,
    pub(super) target_path: RelativePath,
    pub(super) kind: &'static str,
    pub(super) certainty: Certainty,
    pub(super) provenance: Provenance,
}

pub(super) struct CollectedSnapshot {
    pub(super) files: Vec<CollectedFile>,
    pub(super) edges: Vec<RawEdge>,
    pub(super) truncation_reasons: Vec<String>,
}

pub(super) fn file_node_id(path: &RelativePath) -> String {
    format!("file:{}", path.as_str())
}

pub(super) fn symbol_node_id(path: &RelativePath, extraction_id: i64, ordinal: u32) -> String {
    format!("sym:{}:{extraction_id}:{ordinal}", path.as_str())
}

pub(super) fn matches_prefix(path: &RelativePath, prefix: Option<&str>) -> bool {
    let Some(prefix) = prefix else {
        return true;
    };
    let raw = path.as_str();
    raw == prefix
        || raw
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub(super) fn symbol_label(def: &CallDefinition) -> String {
    match &def.symbol.container {
        Some(container) => format!("{container}.{}", def.symbol.name),
        None => def.symbol.name.clone(),
    }
}

pub(super) fn collect_snapshot(
    snapshot: &CallSnapshot<'_>,
    query: &GraphQuery,
) -> Result<CollectedSnapshot, StoreError> {
    let prefix = query.prefix.as_deref();
    let revision = snapshot
        .generation
        .revision
        .as_ref()
        .map(|r| r.as_str().to_owned());
    let mut files = Vec::new();
    let mut reasons = BTreeSet::new();
    for record in &snapshot.files {
        if !matches_prefix(&record.path, prefix) {
            continue;
        }
        if files.len() >= MAX_SCAN_FILES {
            reasons.insert("scan_file_cap".to_owned());
            break;
        }
        files.push(collect_file(snapshot, record, &mut reasons)?);
    }
    let edges = collect_edges(snapshot, &files, prefix, revision.as_deref(), &mut reasons)?;
    Ok(CollectedSnapshot {
        files,
        edges,
        truncation_reasons: reasons.into_iter().collect(),
    })
}

fn collect_file(
    snapshot: &CallSnapshot<'_>,
    record: &rhumbly_index::FileRecord,
    reasons: &mut BTreeSet<String>,
) -> Result<CollectedFile, StoreError> {
    let language = (record.file_state == FileState::Hashed)
        .then(|| language_for_path(&record.path))
        .flatten();
    let Some(lang) = language else {
        return Ok(CollectedFile {
            path: record.path.clone(),
            file_hash: record.content_hash,
            language: None,
            definitions: Vec::new(),
            reference_count: 0,
        });
    };
    let def_scan = snapshot.file_definitions(&record.path, lang, MAX_DEFS_PER_FILE)?;
    if def_scan.cap_hit {
        reasons.insert("file_definition_cap".to_owned());
    }
    let ref_scan = snapshot.file_references(&record.path, lang, MAX_REFS_PER_FILE)?;
    if ref_scan.references.len() >= MAX_REFS_PER_FILE {
        reasons.insert("file_reference_cap".to_owned());
    }
    Ok(CollectedFile {
        path: record.path.clone(),
        file_hash: record.content_hash,
        language: Some(lang),
        definitions: def_scan.definitions,
        reference_count: ref_scan.references.len(),
    })
}

fn collect_edges(
    snapshot: &CallSnapshot<'_>,
    files: &[CollectedFile],
    prefix: Option<&str>,
    revision: Option<&str>,
    reasons: &mut BTreeSet<String>,
) -> Result<Vec<RawEdge>, StoreError> {
    let mut cache = TargetCache::default();
    let mut edges = Vec::new();
    for file in files {
        let mut by_ordinal = BTreeMap::new();
        for def in &file.definitions {
            by_ordinal.insert(def.ordinal, def);
            edges.push(contains_edge(file, def, revision));
            if SymbolKind::BASE_TYPES.contains(&def.symbol.kind) {
                collect_base_edges(
                    snapshot, &mut cache, file, def, prefix, revision, &mut edges,
                )?;
            }
        }
        let Some(lang) = file.language else {
            continue;
        };
        let ref_scan = snapshot.file_references(&file.path, lang, MAX_REFS_PER_FILE)?;
        for reference in &ref_scan.references {
            collect_call_edges(
                snapshot,
                &mut cache,
                file,
                lang,
                reference,
                &by_ordinal,
                prefix,
                revision,
                &mut edges,
                reasons,
            )?;
        }
    }
    Ok(edges)
}

fn contains_edge(file: &CollectedFile, def: &CallDefinition, revision: Option<&str>) -> RawEdge {
    RawEdge {
        source_id: file_node_id(&file.path),
        source_path: file.path.clone(),
        target_id: symbol_node_id(&file.path, def.extraction_id, def.ordinal),
        target_path: file.path.clone(),
        kind: "contains",
        certainty: Certainty::Explicit,
        provenance: Provenance {
            revision: revision.map(str::to_owned),
            file_hash: Some(def.symbol.file_hash.to_string()),
            range: def.symbol.range.map(|r| RangeDto {
                start: r.start(),
                end: r.end(),
            }),
            extractor: def.symbol.extractor.clone(),
            certainty: Certainty::Explicit,
        },
    }
}

fn collect_base_edges(
    snapshot: &CallSnapshot<'_>,
    cache: &mut TargetCache,
    file: &CollectedFile,
    def: &CallDefinition,
    prefix: Option<&str>,
    revision: Option<&str>,
    edges: &mut Vec<RawEdge>,
) -> Result<(), StoreError> {
    let Some(lang) = file.language else {
        return Ok(());
    };
    let bases = snapshot.type_bases(def.extraction_id, def.ordinal)?;
    let source_id = symbol_node_id(&file.path, def.extraction_id, def.ordinal);
    for base in bases {
        let targets = cache.lookup(snapshot, &base, lang, SymbolKind::BASE_TYPES)?;
        for target in targets {
            if !matches_prefix(&target.symbol.path, prefix) {
                continue;
            }
            edges.push(RawEdge {
                source_id: source_id.clone(),
                source_path: file.path.clone(),
                target_id: symbol_node_id(
                    &target.symbol.path,
                    target.extraction_id,
                    target.ordinal,
                ),
                target_path: target.symbol.path.clone(),
                kind: "inherits",
                certainty: Certainty::Candidate,
                provenance: Provenance {
                    revision: revision.map(str::to_owned),
                    file_hash: Some(def.symbol.file_hash.to_string()),
                    range: def.symbol.range.map(|r| RangeDto {
                        start: r.start(),
                        end: r.end(),
                    }),
                    extractor: def.symbol.extractor.clone(),
                    certainty: Certainty::Candidate,
                },
            });
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn collect_call_edges(
    snapshot: &CallSnapshot<'_>,
    cache: &mut TargetCache,
    file: &CollectedFile,
    lang: Language,
    reference: &StoredReference,
    by_ordinal: &BTreeMap<u32, &CallDefinition>,
    prefix: Option<&str>,
    revision: Option<&str>,
    edges: &mut Vec<RawEdge>,
    reasons: &mut BTreeSet<String>,
) -> Result<(), StoreError> {
    let enclosing = reference
        .enclosing
        .and_then(|ord| by_ordinal.get(&ord).copied());
    let (source_id, extractor) = match enclosing {
        Some(def) => (
            symbol_node_id(&file.path, def.extraction_id, def.ordinal),
            def.symbol.extractor.clone(),
        ),
        None => (
            file_node_id(&file.path),
            file.definitions.first().map_or_else(
                || format!("tree-sitter-{}", lang.as_str()),
                |d| d.symbol.extractor.clone(),
            ),
        ),
    };
    let (kinds, edge_kind) = match reference.kind {
        ReferenceKind::MacroCall => (&[SymbolKind::Macro][..], "macro_call"),
        ReferenceKind::Call => (INVOCABLE_KINDS, "calls"),
        // Edges here join names only, which is no evidence that an argument names a method.
        ReferenceKind::MethodValue => return Ok(()),
    };
    let targets = cache.lookup(snapshot, &reference.name, lang, kinds)?;
    if targets.len() >= MAX_TARGETS_PER_CALL {
        reasons.insert("call_target_cap".to_owned());
    }
    for target in targets {
        if !matches_prefix(&target.symbol.path, prefix) {
            continue;
        }
        edges.push(RawEdge {
            source_id: source_id.clone(),
            source_path: file.path.clone(),
            target_id: symbol_node_id(&target.symbol.path, target.extraction_id, target.ordinal),
            target_path: target.symbol.path.clone(),
            kind: edge_kind,
            certainty: Certainty::Candidate,
            provenance: Provenance {
                revision: revision.map(str::to_owned),
                file_hash: file.file_hash.map(|h| h.to_string()),
                range: Some(RangeDto {
                    start: reference.range.start(),
                    end: reference.range.end(),
                }),
                extractor: extractor.clone(),
                certainty: Certainty::Candidate,
            },
        });
    }
    Ok(())
}

#[derive(Default)]
struct TargetCache {
    entries: BTreeMap<(String, Language, bool), Vec<CallDefinition>>,
}

impl TargetCache {
    fn lookup(
        &mut self,
        snapshot: &CallSnapshot<'_>,
        name: &str,
        lang: Language,
        kinds: &'static [SymbolKind],
    ) -> Result<&[CallDefinition], StoreError> {
        let is_macro = kinds == [SymbolKind::Macro];
        let key = (name.to_owned(), lang, is_macro);
        if !self.entries.contains_key(&key) {
            let query = SymbolQuery {
                name,
                ignore_case: lang == Language::Php,
                kinds,
            };
            let scan = snapshot.definitions(&query, Some(lang), MAX_TARGETS_PER_CALL)?;
            self.entries.insert(key.clone(), scan.definitions);
        }
        Ok(self.entries.get(&key).map_or(&[], Vec::as_slice))
    }
}
