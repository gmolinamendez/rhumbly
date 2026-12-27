use super::{
    SemanticCache, SiteKey, ground_source_site, is_verified_ref_edge, matches_def_span,
    matches_ts_span, resolve_enclosing, upgraded_site,
};
use crate::calls::{CallSite, Enclosing, state::State};
use rhumbly_core::{RelativePath, language_for_path};
use rhumbly_store::{CallDefinition, CallReference, StoreError};
use std::collections::BTreeSet;

pub(in crate::calls) fn collect_scip_refs(
    state: &mut State<'_, '_>,
    name: &str,
    qualifier: Option<&str>,
    ts_sites: &[CallReference],
    cap: usize,
    definitions: &[CallDefinition],
) -> Result<(Vec<CallSite>, BTreeSet<SiteKey>), StoreError> {
    let mut cache = SemanticCache::default();
    let mut sites = Vec::new();
    let mut seen = BTreeSet::new();
    let mut upgraded_ts = BTreeSet::new();

    for def in definitions.iter().take(cap) {
        if state.stopped() {
            break;
        }
        collect_for_definition(
            state,
            &mut cache,
            def,
            qualifier,
            ts_sites,
            cap,
            &mut sites,
            &mut seen,
            &mut upgraded_ts,
        )?;
    }

    sites.sort_by(|a, b| {
        (a.name != name, &a.path, a.range.start(), a.range.end()).cmp(&(
            b.name != name,
            &b.path,
            b.range.start(),
            b.range.end(),
        ))
    });
    sites.truncate(cap);
    Ok((sites, upgraded_ts))
}

#[allow(clippy::too_many_arguments)]
fn collect_for_definition(
    state: &mut State<'_, '_>,
    cache: &mut SemanticCache,
    def: &CallDefinition,
    qualifier: Option<&str>,
    ts_sites: &[CallReference],
    cap: usize,
    sites: &mut Vec<CallSite>,
    seen: &mut BTreeSet<(RelativePath, u64, u64)>,
    upgraded_ts: &mut BTreeSet<(RelativePath, u64, u64)>,
) -> Result<(), StoreError> {
    let Some(def_hit) = state.ground.definition(def) else {
        return Ok(());
    };
    let target_hash = *def_hit.provenance.file_hash.as_bytes();
    let found = state.snapshot.semantic_edges_to_target(
        target_hash,
        def_hit.byte_range.start(),
        def_hit.byte_range.end(),
        cap,
    );
    let Some(edges) = state.guard(found)? else {
        return Ok(());
    };
    for edge in edges {
        if state.stopped() {
            break;
        }
        if !is_verified_ref_edge(&edge) || edge.target_file_hash != Some(target_hash) {
            continue;
        }
        let (Some(ts), Some(te)) = (edge.target_start, edge.target_end) else {
            continue;
        };
        if !matches_def_span(ts, te, def_hit.byte_range, def_hit.name_range) {
            continue;
        }
        let indices = cache
            .file_indices(&state.snapshot.files, edge.source_file_hash)
            .to_vec();
        for idx in indices {
            let source_path = state.snapshot.files[idx].path.clone();
            let ts_match = ts_sites.iter().find(|row| {
                row.path == source_path
                    && matches_ts_span(
                        edge.source_start,
                        edge.source_end,
                        row.reference.range,
                        row.reference.name_range,
                    )
            });
            let site = if let Some(ts_row) = ts_match {
                if qualifier.is_some_and(|wanted| !state.qualifier_matches(ts_row, wanted)) {
                    continue;
                }
                let Some((site, _)) = state.reference(ts_row) else {
                    continue;
                };
                upgraded_ts.insert((
                    ts_row.path.clone(),
                    ts_row.reference.range.start(),
                    ts_row.reference.range.end(),
                ));
                upgraded_site(site, &edge.extractor)
            } else {
                if qualifier.is_some_and(|wanted| {
                    !container_matches_qualifier(
                        def.symbol.container.as_deref(),
                        wanted,
                        state.request.ignore_case,
                    )
                }) {
                    continue;
                }
                let Some(lang) = language_for_path(&source_path) else {
                    continue;
                };
                let enclosing = resolve_enclosing(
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
                    enclosing.as_ref().map(|(_, hit)| Enclosing::from(hit)),
                ) else {
                    continue;
                };
                site
            };
            if seen.insert((site.path.clone(), site.range.start(), site.range.end())) {
                sites.push(site);
            }
        }
    }
    Ok(())
}

fn container_matches_qualifier(container: Option<&str>, wanted: &str, ignore_case: bool) -> bool {
    let Some(container) = container else {
        return false;
    };
    let eq = |a: &str, b: &str| a == b || (ignore_case && a.eq_ignore_ascii_case(b));
    eq(container, wanted)
        || container
            .rsplit('.')
            .next()
            .is_some_and(|last| eq(last, wanted))
}
