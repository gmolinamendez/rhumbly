//! Bounded SCIP protobuf ingestion into the workspace semantic store.

use crate::{IndexError, create_index_dir, lock_index, open_store};
use rhumbly_adapters::{
    ExtractLimits, extractor_for,
    scip::{Document, Index, PositionEncoding, Positions, ScipError, decode},
};
use rhumbly_core::{
    ByteRange, Certainty, ExtractionStatus, ReferenceKind, RelativePath, language_for_path,
    needs_terminal_escape,
};
use rhumbly_store::{SemanticEdgeInput, SemanticEdgeKind, SemanticIndexInput, SemanticSymbolInput};
use rhumbly_workspace::{WalkLimits, discover, open_regular_file, open_regular_path_no_follow};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::Path,
};

pub(crate) const MAX_SCIP_BYTES: usize = 128 * 1024 * 1024;
const MAX_METADATA_CHARS: usize = 128;
const MAX_SCIP_SYMBOL_CHARS: usize = 65_536;
const DEFINITION_ROLE_MASK: u64 = 0x1;

/// Summary of one SCIP semantic index import.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct ScipImportReport {
    /// Extractor label recorded in the store (`rhumbly.scip.<tool>/1`).
    pub extractor: String,
    /// Tool name from SCIP metadata, when non-empty.
    pub tool_name: Option<String>,
    /// Tool version from SCIP metadata, when non-empty.
    pub tool_version: Option<String>,
    /// Valid workspace documents read and processed.
    pub documents_processed: usize,
    /// Valid symbol occurrences represented by the imported definitions and references.
    #[serde(skip)]
    pub occurrences_imported: usize,
    /// Definition rows persisted in `semantic_symbol`.
    pub symbols_imported: usize,
    /// Edge rows persisted in `semantic_edge`.
    pub edges_imported: usize,
    /// Documents skipped due to invalid paths, symlinks, size bounds, or invalid UTF-8.
    pub skipped_documents: usize,
    /// Occurrences or relationships skipped due to invalid/empty/ambiguous ranges or oversized symbols.
    pub skipped_occurrences: usize,
}

type DefinitionTarget = ([u8; 32], u64, u64);

struct ParsedDocument<'a> {
    doc_idx: usize,
    file_hash: [u8; 32],
    def_spans: Vec<(u64, u64, &'a str)>,
    doc_defs: HashMap<&'a str, (u64, u64)>,
    ref_occurrences: Vec<(u64, u64, &'a str)>,
    call_spans: Vec<(u64, u64, u64, u64)>,
}

/// Validates, decodes, and imports a SCIP protobuf index for the workspace discovered at `start`.
pub fn import_scip(start: &Path, scip_path: &Path) -> Result<ScipImportReport, IndexError> {
    import_scip_bytes(start, &read_scip_bytes(scip_path)?, None)
}

pub(crate) fn import_scip_bytes(
    start: &Path,
    bytes: &[u8],
    generation: Option<crate::GenerationId>,
) -> Result<ScipImportReport, IndexError> {
    let scip_index = decode(bytes)?;

    let workspace = discover(start)?;
    let directory = create_index_dir(&workspace)?;
    let _lock = lock_index(&directory)?;
    let (_, mut store) = open_store(&workspace, &directory)?;
    let (published, files) = store.published_snapshot()?.ok_or(IndexError::NotIndexed)?;
    if generation.is_some_and(|expected| expected != published.id) {
        return Err(IndexError::SemanticGenerationChanged);
    }
    let published_files: HashMap<_, _> = files
        .into_iter()
        .map(|file| (file.path, file.content_hash))
        .collect();

    let tool = sanitize_tool(scip_index.metadata.tool_name);
    let extractor = format!("rhumbly.scip.{tool}/1");
    let tool_name = optional_bounded(scip_index.metadata.tool_name);
    let tool_version = optional_bounded(scip_index.metadata.tool_version);

    let mut symbols = Vec::new();
    let mut definitions = HashMap::new();
    let mut parsed_docs = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut skipped_documents = 0usize;
    let mut skipped_occurrences = 0usize;

    for (doc_idx, doc) in scip_index.documents.iter().enumerate() {
        let Ok(rel_path) = RelativePath::new(doc.relative_path) else {
            skipped_documents += 1;
            continue;
        };
        let Some(published_hash) = published_files.get(&rel_path) else {
            skipped_documents += 1;
            continue;
        };
        if !seen_paths.insert(rel_path.clone()) {
            skipped_documents += 1;
            continue;
        }
        let Some(source) = read_workspace_text(&workspace.root, &rel_path) else {
            skipped_documents += 1;
            continue;
        };
        if generation.is_some()
            && published_hash.as_ref().map(|hash| hash.as_bytes()) != Some(&source.0)
        {
            skipped_documents += 1;
            continue;
        }
        let parsed = parse_document(
            source,
            &rel_path,
            doc_idx,
            doc,
            &mut symbols,
            &mut definitions,
            &mut skipped_occurrences,
        );
        parsed_docs.push(parsed);
    }

    let occurrences_imported = symbols_count(&parsed_docs);
    if generation.is_some() {
        if parsed_docs.is_empty() {
            return Err(IndexError::EmptyGeneratedScip("documents"));
        }
        if occurrences_imported == 0 {
            return Err(IndexError::EmptyGeneratedScip("occurrences"));
        }
    }

    let mut edges = Vec::new();
    for parsed in &parsed_docs {
        collect_reference_edges(parsed, &definitions, &mut edges);
        collect_relationship_edges(
            &scip_index,
            parsed,
            &definitions,
            &mut edges,
            &mut skipped_occurrences,
        );
    }

    let skipped_count =
        u64::try_from(skipped_documents.saturating_add(skipped_occurrences)).unwrap_or(u64::MAX);
    let status = if skipped_count == 0 {
        ExtractionStatus::Ok
    } else {
        ExtractionStatus::Partial
    };

    let input = SemanticIndexInput {
        extractor: extractor.clone(),
        tool_name: tool_name.clone(),
        tool_version: tool_version.clone(),
        revision: workspace.revision,
        status,
        skipped_count,
        symbols,
        edges,
    };
    let summary = store.replace_semantic_index(&input)?;

    Ok(ScipImportReport {
        extractor,
        tool_name,
        tool_version,
        documents_processed: parsed_docs.len(),
        occurrences_imported,
        symbols_imported: summary.symbols,
        edges_imported: summary.edges,
        skipped_documents,
        skipped_occurrences,
    })
}

fn symbols_count(documents: &[ParsedDocument<'_>]) -> usize {
    documents
        .iter()
        .map(|doc| doc.def_spans.len() + doc.ref_occurrences.len())
        .sum()
}

pub(crate) fn read_scip_bytes(scip_path: &Path) -> Result<Vec<u8>, IndexError> {
    let metadata =
        fs::symlink_metadata(scip_path).map_err(|source| IndexError::io(scip_path, source))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(IndexError::UnexpectedType {
            path: scip_path.to_owned(),
            expected: "regular file",
        });
    }
    if metadata.len() > MAX_SCIP_BYTES as u64 {
        return Err(IndexError::Scip(ScipError::Limit("input")));
    }
    let file = open_regular_path_no_follow(scip_path)
        .map_err(|source| IndexError::io(scip_path, source))?;
    let mut bytes = Vec::new();
    file.take((MAX_SCIP_BYTES as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| IndexError::io(scip_path, source))?;
    if bytes.len() > MAX_SCIP_BYTES {
        return Err(IndexError::Scip(ScipError::Limit("input")));
    }
    Ok(bytes)
}

fn read_workspace_text(root: &Path, path: &RelativePath) -> Option<([u8; 32], String)> {
    let max_bytes = WalkLimits::default().max_file_bytes;
    let file = open_regular_file(root, path).ok()??;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if u64::try_from(bytes.len()).ok()? > max_bytes {
        return None;
    }
    let hash = *blake3::hash(&bytes).as_bytes();
    let text = String::from_utf8(bytes).ok()?;
    Some((hash, text))
}

fn parse_document<'a>(
    (file_hash, text): ([u8; 32], String),
    rel_path: &RelativePath,
    doc_idx: usize,
    doc: &Document<'a>,
    symbols: &mut Vec<SemanticSymbolInput>,
    definitions: &mut HashMap<&'a str, DefinitionTarget>,
    skipped_occurrences: &mut usize,
) -> ParsedDocument<'a> {
    let positions = Positions::new(&text);

    let mut def_spans = Vec::new();
    let mut doc_defs = HashMap::new();
    let mut ref_occurrences = Vec::new();

    for occ in &doc.occurrences {
        if occ.symbol.is_empty() {
            continue;
        }
        if !valid_symbol(occ.symbol) {
            *skipped_occurrences += 1;
            continue;
        }
        let Some(range) = occ
            .range
            .as_deref()
            .and_then(|raw| convert_non_empty_range(&positions, raw, doc.position_encoding))
        else {
            *skipped_occurrences += 1;
            continue;
        };

        if occ.symbol_roles & DEFINITION_ROLE_MASK != 0 {
            symbols.push(SemanticSymbolInput {
                scip_symbol: occ.symbol.to_owned(),
                file_hash,
                start_byte: range.start(),
                end_byte: range.end(),
            });
            definitions
                .entry(occ.symbol)
                .or_insert((file_hash, range.start(), range.end()));
            doc_defs
                .entry(occ.symbol)
                .or_insert((range.start(), range.end()));

            let enclosing = occ
                .enclosing_range
                .as_deref()
                .and_then(|raw| convert_non_empty_range(&positions, raw, doc.position_encoding))
                .filter(|enc| enc.start() <= range.start() && range.end() <= enc.end())
                .unwrap_or(range);
            def_spans.push((enclosing.start(), enclosing.end(), occ.symbol));
        } else {
            ref_occurrences.push((range.start(), range.end(), occ.symbol));
        }
    }

    let call_spans = extract_call_spans(rel_path, text.as_bytes());
    ParsedDocument {
        doc_idx,
        file_hash,
        def_spans,
        doc_defs,
        ref_occurrences,
        call_spans,
    }
}

fn extract_call_spans(path: &RelativePath, source: &[u8]) -> Vec<(u64, u64, u64, u64)> {
    let Some(language) = language_for_path(path) else {
        return Vec::new();
    };
    let Ok(extraction) = extractor_for(language).extract(source, &ExtractLimits::default()) else {
        return Vec::new();
    };
    extraction
        .references
        .into_iter()
        // Passing a method, or a property that looks like one, calls nothing.
        .filter(|reference| reference.kind != ReferenceKind::MethodValue)
        .map(|r| {
            (
                r.range.start(),
                r.range.end(),
                r.name_range.start(),
                r.name_range.end(),
            )
        })
        .collect()
}

fn convert_non_empty_range(
    positions: &Positions<'_>,
    raw: &[u32],
    encoding: PositionEncoding,
) -> Option<ByteRange> {
    let span = positions.range(raw, encoding).ok()?;
    let range = ByteRange::new(
        u64::try_from(span.start).ok()?,
        u64::try_from(span.end).ok()?,
    )
    .ok()?;
    (!range.is_empty()).then_some(range)
}

fn collect_reference_edges(
    parsed: &ParsedDocument<'_>,
    definitions: &HashMap<&str, DefinitionTarget>,
    edges: &mut Vec<SemanticEdgeInput>,
) {
    for &(source_start, source_end, target_symbol) in &parsed.ref_occurrences {
        let source_symbol =
            tightest_enclosing(&parsed.def_spans, source_start, source_end).map(str::to_owned);
        let (target_file_hash, target_start, target_end) =
            lookup_target(definitions, target_symbol);
        let kind = if overlaps_call_site(&parsed.call_spans, source_start, source_end) {
            SemanticEdgeKind::Call
        } else {
            SemanticEdgeKind::Reference
        };
        edges.push(SemanticEdgeInput {
            source_file_hash: parsed.file_hash,
            source_start,
            source_end,
            source_symbol,
            target_symbol: target_symbol.to_owned(),
            target_file_hash,
            target_start,
            target_end,
            kind,
            certainty: Certainty::VerifiedStatic,
        });
    }
}

fn overlaps_call_site(spans: &[(u64, u64, u64, u64)], start: u64, end: u64) -> bool {
    spans
        .iter()
        .any(|&(ts_start, ts_end, name_start, name_end)| {
            ts_start <= start && end <= ts_end && start < name_end && name_start < end
        })
}

fn collect_relationship_edges(
    index: &Index<'_>,
    parsed: &ParsedDocument<'_>,
    definitions: &HashMap<&str, DefinitionTarget>,
    edges: &mut Vec<SemanticEdgeInput>,
    skipped_occurrences: &mut usize,
) {
    for info in &index.documents[parsed.doc_idx].symbols {
        let relevant = info
            .relationships
            .iter()
            .filter(|rel| rel.is_implementation || rel.is_type_definition)
            .count();
        if relevant == 0 {
            continue;
        }
        if info.symbol.is_empty() || !valid_symbol(info.symbol) {
            *skipped_occurrences += relevant;
            continue;
        }
        let source_span = parsed
            .doc_defs
            .get(info.symbol)
            .map(|&(start, end)| (parsed.file_hash, start, end))
            .or_else(|| definitions.get(info.symbol).copied());
        let Some((source_file_hash, source_start, source_end)) = source_span else {
            *skipped_occurrences += relevant;
            continue;
        };

        for rel in &info.relationships {
            if !rel.is_implementation && !rel.is_type_definition {
                continue;
            }
            if rel.symbol.is_empty() || !valid_symbol(rel.symbol) {
                *skipped_occurrences += 1;
                continue;
            }
            let (target_file_hash, target_start, target_end) =
                lookup_target(definitions, rel.symbol);
            if rel.is_implementation {
                edges.push(SemanticEdgeInput {
                    source_file_hash,
                    source_start,
                    source_end,
                    source_symbol: Some(info.symbol.to_owned()),
                    target_symbol: rel.symbol.to_owned(),
                    target_file_hash,
                    target_start,
                    target_end,
                    kind: SemanticEdgeKind::Implementation,
                    certainty: Certainty::Candidate,
                });
            }
            if rel.is_type_definition {
                edges.push(SemanticEdgeInput {
                    source_file_hash,
                    source_start,
                    source_end,
                    source_symbol: Some(info.symbol.to_owned()),
                    target_symbol: rel.symbol.to_owned(),
                    target_file_hash,
                    target_start,
                    target_end,
                    kind: SemanticEdgeKind::TypeDefinition,
                    certainty: Certainty::VerifiedStatic,
                });
            }
        }
    }
}

fn tightest_enclosing<'a>(spans: &[(u64, u64, &'a str)], start: u64, end: u64) -> Option<&'a str> {
    spans
        .iter()
        .filter(|&&(enc_start, enc_end, _)| enc_start <= start && end <= enc_end)
        .min_by_key(|&&(enc_start, enc_end, sym)| (enc_end - enc_start, enc_start, sym))
        .map(|&(_, _, sym)| sym)
}

fn lookup_target(
    definitions: &HashMap<&str, DefinitionTarget>,
    symbol: &str,
) -> (Option<[u8; 32]>, Option<u64>, Option<u64>) {
    match definitions.get(symbol) {
        Some(&(hash, start, end)) => (Some(hash), Some(start), Some(end)),
        None => (None, None, None),
    }
}

fn valid_symbol(symbol: &str) -> bool {
    let chars = symbol.chars().count();
    (1..=MAX_SCIP_SYMBOL_CHARS).contains(&chars)
}

fn sanitize_tool(raw: &str) -> String {
    let sanitized: String = raw
        .chars()
        .filter_map(|ch| {
            let lower = ch.to_ascii_lowercase();
            (lower.is_ascii_lowercase() || lower.is_ascii_digit() || matches!(lower, '_' | '-'))
                .then_some(lower)
        })
        .take(100)
        .collect();
    if sanitized.is_empty() {
        "generic".to_owned()
    } else {
        sanitized
    }
}

fn optional_bounded(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|&ch| !needs_terminal_escape(ch))
        .take(MAX_METADATA_CHARS)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}
