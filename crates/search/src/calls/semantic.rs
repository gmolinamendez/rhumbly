//! Grounding and resolution helpers for persisted SCIP semantic edges.

pub(super) mod callees;
pub(super) mod callers;
pub(super) mod refs;

use super::{CallSite, CandidateTarget, Enclosing, INVOCABLE, state::State};
use crate::symbols::{SymbolHit, SymbolProvenance};
use rhumbly_core::{
    ByteRange, Certainty, ContentHash, Language, ReferenceKind, RelativePath, SymbolKind,
    language_for_path,
};
use rhumbly_index::FileRecord;
use rhumbly_store::{CallDefinition, SemanticEdgeKind, StoreError, StoredSemanticEdge};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
};

pub(super) type SiteKey = (RelativePath, u64, u64);

/// Lazily indexed generation file hashes and per-file definitions for SCIP grounding.
#[derive(Default)]
pub(super) struct SemanticCache {
    hash_to_files: Option<HashMap<[u8; 32], Vec<usize>>>,
    file_defs: BTreeMap<(RelativePath, Language), Vec<CallDefinition>>,
}

impl SemanticCache {
    pub(super) fn file_indices(&mut self, files: &[FileRecord], hash: [u8; 32]) -> &[usize] {
        let map = self.hash_to_files.get_or_insert_with(|| {
            let mut by_hash: HashMap<[u8; 32], Vec<usize>> = HashMap::new();
            for (idx, file) in files.iter().enumerate() {
                if let Some(content_hash) = file.content_hash {
                    by_hash
                        .entry(*content_hash.as_bytes())
                        .or_default()
                        .push(idx);
                }
            }
            by_hash
        });
        map.get(&hash).map_or(&[], Vec::as_slice)
    }

    pub(super) fn definitions_for_file(
        &mut self,
        state: &mut State<'_, '_>,
        path: &RelativePath,
        language: Language,
    ) -> Result<&[CallDefinition], StoreError> {
        let key = (path.clone(), language);
        if !self.file_defs.contains_key(&key) {
            let found = state
                .snapshot
                .file_definitions(path, language, super::FILE_DEFINITION_CAP);
            let Some(scan) = state.guard(found)? else {
                return Ok(&[]);
            };
            state.ground.files.skipped.invalid_index_entries += scan.invalid;
            self.file_defs.insert(key.clone(), scan.definitions);
        }
        Ok(self.file_defs.get(&key).map_or(&[], Vec::as_slice))
    }
}

pub(super) fn is_verified_call_edge(edge: &StoredSemanticEdge) -> bool {
    edge.certainty == Certainty::VerifiedStatic && edge.kind == SemanticEdgeKind::Call
}

pub(super) fn is_verified_ref_edge(edge: &StoredSemanticEdge) -> bool {
    edge.certainty == Certainty::VerifiedStatic
        && matches!(
            edge.kind,
            SemanticEdgeKind::Call | SemanticEdgeKind::Reference
        )
}

pub(super) fn matches_ts_span(
    scip_start: u64,
    scip_end: u64,
    ts_range: ByteRange,
    ts_name_range: ByteRange,
) -> bool {
    ts_range.start() <= scip_start
        && scip_end <= ts_range.end()
        && scip_start < ts_name_range.end()
        && ts_name_range.start() < scip_end
}

pub(super) fn matches_def_span(
    target_start: u64,
    target_end: u64,
    def_range: ByteRange,
    def_name_range: ByteRange,
) -> bool {
    matches_ts_span(target_start, target_end, def_range, def_name_range)
}

pub(super) fn upgraded_site(mut site: CallSite, extractor: &str) -> CallSite {
    site.provenance.certainty = Certainty::VerifiedStatic;
    site.provenance.extractor = extractor.to_owned();
    site
}

pub(super) fn verified_target(definition: SymbolHit, extractor: &str) -> CandidateTarget {
    CandidateTarget {
        definition,
        certainty: Certainty::VerifiedStatic,
        resolution: "scip",
        resolver: Cow::Owned(extractor.to_owned()),
    }
}

/// Verifies that `hash` belongs to a published file in the current generation and grounds on disk.
pub(super) fn verify_file_hash(
    state: &mut State<'_, '_>,
    cache: &mut SemanticCache,
    hash: [u8; 32],
) -> bool {
    let indices: Vec<usize> = cache.file_indices(&state.snapshot.files, hash).to_vec();
    let expected = ContentHash::new(hash);
    indices.into_iter().any(|idx| {
        let path = &state.snapshot.files[idx].path;
        state.ground.files.load(path, expected)
    })
}

/// Grounds a SCIP source span directly from on-disk verified bytes.
pub(super) fn ground_source_site(
    state: &mut State<'_, '_>,
    file_idx: usize,
    start_u64: u64,
    end_u64: u64,
    extractor: &str,
    enclosing: Option<Enclosing>,
) -> Option<CallSite> {
    let file = &state.snapshot.files[file_idx];
    let language = language_for_path(&file.path)?;
    if state
        .request
        .language
        .is_some_and(|wanted| wanted != language)
    {
        return None;
    }
    if state.worktree_scope.is_some_and(|scope| {
        scope
            .binary_search_by(|entry| entry.path.cmp(&file.path))
            .is_err()
    }) {
        return None;
    }
    let hash = file.content_hash?;
    if !state.ground.files.load(&file.path, hash) {
        return None;
    }
    let verified = state.ground.files.cache.current()?;
    let start = usize::try_from(start_u64).ok()?;
    let end = usize::try_from(end_u64).ok()?;
    if start >= end || end > verified.buffer.len() {
        return None;
    }
    let name = std::str::from_utf8(verified.buffer.get(start..end)?).ok()?;
    let (line, column) = verified.position(start)?;
    let range = ByteRange::new(start_u64, end_u64).ok()?;
    Some(CallSite {
        path: file.path.clone(),
        language,
        kind: ReferenceKind::Call,
        name: name.to_owned(),
        receiver: rhumbly_core::ReceiverKind::None,
        receiver_type: None,
        qualifier: None,
        line,
        column,
        range,
        name_range: range,
        snippet: verified.line_snippet(start, end),
        enclosing,
        provenance: SymbolProvenance {
            revision: state.snapshot.generation.revision.clone(),
            file_hash: hash,
            extractor: extractor.to_owned(),
            certainty: Certainty::VerifiedStatic,
        },
    })
}

/// Finds and grounds the tightest indexed definition enclosing `[start, end]` in `path`.
pub(super) fn resolve_enclosing(
    state: &mut State<'_, '_>,
    cache: &mut SemanticCache,
    path: &RelativePath,
    language: Language,
    start: u64,
    end: u64,
) -> Result<Option<(CallDefinition, SymbolHit)>, StoreError> {
    let defs = cache.definitions_for_file(state, path, language)?;
    let best = defs
        .iter()
        .filter_map(|def| {
            let range = def.symbol.range?;
            (range.start() <= start && end <= range.end()).then_some((
                range.len(),
                def.ordinal,
                def.clone(),
            ))
        })
        .min_by_key(|(len, ordinal, _)| (*len, *ordinal))
        .map(|(_, _, def)| def);
    let Some(def) = best else {
        return Ok(None);
    };
    Ok(state.ground.definition(&def).map(|hit| (def, hit)))
}

/// Resolves and grounds the target definition hit for a workspace-local SCIP edge.
pub(super) fn resolve_target_hit(
    state: &mut State<'_, '_>,
    cache: &mut SemanticCache,
    edge: &StoredSemanticEdge,
    target_hash: [u8; 32],
    target_start: u64,
    target_end: u64,
    has_ts_match: bool,
) -> Result<Option<SymbolHit>, StoreError> {
    let indices = cache
        .file_indices(&state.snapshot.files, target_hash)
        .to_vec();
    let expected = ContentHash::new(target_hash);
    for idx in indices {
        let path = state.snapshot.files[idx].path.clone();
        if !state.ground.files.load(&path, expected) {
            continue;
        }
        let Some(language) = language_for_path(&path) else {
            continue;
        };
        let defs = cache.definitions_for_file(state, &path, language)?;
        if let Some(def) = matching_target_def(defs, target_start, target_end, has_ts_match)
            && let Some(hit) = state.ground.definition(&def)
        {
            return Ok(Some(hit));
        }
        if defs.is_empty() && has_ts_match {
            return Ok(fallback_target_hit(
                state,
                &path,
                language,
                expected,
                (target_start, target_end),
                &edge.extractor,
            ));
        }
    }
    Ok(None)
}

fn matching_target_def(
    defs: &[CallDefinition],
    target_start: u64,
    target_end: u64,
    has_ts_match: bool,
) -> Option<CallDefinition> {
    defs.iter()
        .filter_map(|def| {
            let range = def.symbol.range?;
            let name_range = def.symbol.name_range.unwrap_or(range);
            let allowed = has_ts_match || INVOCABLE.contains(&def.symbol.kind);
            (allowed && matches_def_span(target_start, target_end, range, name_range)).then_some((
                range.len(),
                def.ordinal,
                def.clone(),
            ))
        })
        .min_by_key(|(len, ordinal, _)| (*len, *ordinal))
        .map(|(_, _, def)| def)
}

fn fallback_target_hit(
    state: &State<'_, '_>,
    path: &RelativePath,
    language: Language,
    hash: ContentHash,
    (start_u64, end_u64): (u64, u64),
    extractor: &str,
) -> Option<SymbolHit> {
    let verified = state.ground.files.cache.current()?;
    let start = usize::try_from(start_u64).ok()?;
    let end = usize::try_from(end_u64).ok()?;
    if start >= end || end > verified.buffer.len() {
        return None;
    }
    let name = std::str::from_utf8(verified.buffer.get(start..end)?).ok()?;
    let (line, column) = verified.position(start)?;
    let byte_range = ByteRange::new(start_u64, end_u64).ok()?;
    Some(SymbolHit {
        path: path.clone(),
        kind: SymbolKind::Function,
        name: name.to_owned(),
        qualified_name: name.to_owned(),
        language,
        line,
        column,
        byte_range,
        name_range: byte_range,
        snippet: None,
        source: None,
        signature: verified.line_snippet(start, end),
        provenance: SymbolProvenance {
            revision: state.snapshot.generation.revision.clone(),
            file_hash: hash,
            extractor: extractor.to_owned(),
            certainty: Certainty::VerifiedStatic,
        },
    })
}
