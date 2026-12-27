use super::{
    SemanticCache, SiteKey, ground_source_site, is_verified_call_edge, matches_def_span,
    matches_ts_span, resolve_enclosing, upgraded_site, verify_file_hash,
};
use crate::{
    calls::{CallSite, Enclosing, Root, state::State},
    symbols::SymbolHit,
};
use rhumbly_core::{RelativePath, language_for_path};
use rhumbly_store::{CallDefinition, CallReference, StoreError, StoredSemanticEdge};
use std::collections::BTreeSet;

pub(in crate::calls) struct VerifiedIncoming {
    pub(in crate::calls) site: CallSite,
    pub(in crate::calls) caller: Option<(CallDefinition, SymbolHit)>,
    pub(in crate::calls) extractor: String,
}

type SeenKey = (Option<(RelativePath, i64, u32)>, RelativePath, u64, u64);

pub(in crate::calls) fn collect_scip_incoming(
    state: &mut State<'_, '_>,
    cache: &mut SemanticCache,
    target: &Root,
    ts_sites: &[CallReference],
) -> Result<(Vec<VerifiedIncoming>, BTreeSet<SiteKey>), StoreError> {
    let target_hash = *target.1.provenance.file_hash.as_bytes();
    if target.0.extraction_id < 0 || !verify_file_hash(state, cache, target_hash) {
        return Ok((Vec::new(), BTreeSet::new()));
    }
    let cap = state.limits().candidate_cap;
    let found = state.snapshot.semantic_edges_to_target(
        target_hash,
        target.1.byte_range.start(),
        target.1.byte_range.end(),
        cap,
    );
    let Some(edges) = state.guard(found)? else {
        return Ok((Vec::new(), BTreeSet::new()));
    };

    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    let mut upgraded_ts = BTreeSet::new();

    for edge in edges {
        if state.stopped() {
            break;
        }
        if !edge_matches_target(&edge, target_hash, target) {
            continue;
        }
        collect_for_edge(
            state,
            cache,
            &edge,
            ts_sites,
            &mut items,
            &mut seen,
            &mut upgraded_ts,
        )?;
    }

    items.sort_by(|a, b| {
        (&a.site.path, a.site.range.start(), a.site.range.end()).cmp(&(
            &b.site.path,
            b.site.range.start(),
            b.site.range.end(),
        ))
    });
    Ok((items, upgraded_ts))
}

fn edge_matches_target(edge: &StoredSemanticEdge, target_hash: [u8; 32], target: &Root) -> bool {
    if !is_verified_call_edge(edge) || edge.target_file_hash != Some(target_hash) {
        return false;
    }
    let (Some(ts), Some(te)) = (edge.target_start, edge.target_end) else {
        return false;
    };
    matches_def_span(ts, te, target.1.byte_range, target.1.name_range)
}

fn collect_for_edge(
    state: &mut State<'_, '_>,
    cache: &mut SemanticCache,
    edge: &StoredSemanticEdge,
    ts_sites: &[CallReference],
    items: &mut Vec<VerifiedIncoming>,
    seen: &mut BTreeSet<SeenKey>,
    upgraded_ts: &mut BTreeSet<(RelativePath, u64, u64)>,
) -> Result<(), StoreError> {
    let indices = cache
        .file_indices(&state.snapshot.files, edge.source_file_hash)
        .to_vec();
    for idx in indices {
        let source_path = state.snapshot.files[idx].path.clone();
        if state.worktree_scope.is_some_and(|files| {
            files
                .binary_search_by(|file| file.path.cmp(&source_path))
                .is_err()
        }) {
            continue;
        }
        let Some(lang) = language_for_path(&source_path) else {
            continue;
        };
        if state.request.language.is_some_and(|wanted| wanted != lang) {
            continue;
        }
        let ts_match = ts_sites.iter().find(|row| {
            row.path == source_path
                && matches_ts_span(
                    edge.source_start,
                    edge.source_end,
                    row.reference.range,
                    row.reference.name_range,
                )
        });
        let (site, caller) = if let Some(ts_row) = ts_match {
            let Some((site, hit)) = state.reference(ts_row) else {
                continue;
            };
            upgraded_ts.insert((
                ts_row.path.clone(),
                ts_row.reference.range.start(),
                ts_row.reference.range.end(),
            ));
            (
                upgraded_site(site, &edge.extractor),
                ts_row.enclosing.clone().zip(hit),
            )
        } else {
            let caller = resolve_enclosing(
                state,
                cache,
                &source_path,
                lang,
                edge.source_start,
                edge.source_end,
            )?;
            let Some(site) = ground_source_site(
                state,
                idx,
                edge.source_start,
                edge.source_end,
                &edge.extractor,
                caller.as_ref().map(|(_, hit)| Enclosing::from(hit)),
            ) else {
                continue;
            };
            (site, caller)
        };
        let key: SeenKey = (
            caller
                .as_ref()
                .map(|(def, _)| (def.symbol.path.clone(), def.extraction_id, def.ordinal)),
            site.path.clone(),
            site.range.start(),
            site.range.end(),
        );
        if seen.insert(key) {
            items.push(VerifiedIncoming {
                site,
                caller,
                extractor: edge.extractor.clone(),
            });
        }
    }
    Ok(())
}
