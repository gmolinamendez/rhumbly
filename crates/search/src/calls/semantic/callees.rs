use super::{
    SemanticCache, ground_source_site, is_verified_call_edge, matches_ts_span, resolve_target_hit,
    upgraded_site, verified_target, verify_file_hash,
};
use crate::calls::{CallSite, CandidateTarget, Enclosing, Root, source::Location, state::State};
use rhumbly_core::{RelativePath, language_for_path};
use rhumbly_store::{StoreError, StoredReference, StoredSemanticEdge};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::calls) struct ScipCalleeSite {
    pub(in crate::calls) site: CallSite,
    pub(in crate::calls) targets: Vec<CandidateTarget>,
}

struct SiteAccumulator {
    site: CallSite,
    targets: Vec<CandidateTarget>,
    seen_targets: BTreeSet<(RelativePath, u64, u64)>,
}

pub(in crate::calls) fn collect_scip_callees(
    state: &mut State<'_, '_>,
    cache: &mut SemanticCache,
    root: &Root,
    ts_sites: &[StoredReference],
) -> Result<(Vec<ScipCalleeSite>, BTreeSet<usize>), StoreError> {
    let source_hash = *root.1.provenance.file_hash.as_bytes();
    if root.0.extraction_id < 0 || !verify_file_hash(state, cache, source_hash) {
        return Ok((Vec::new(), BTreeSet::new()));
    }
    let root_indices = cache
        .file_indices(&state.snapshot.files, source_hash)
        .to_vec();
    let Some(&root_file_idx) = root_indices
        .iter()
        .find(|&&idx| state.snapshot.files[idx].path == root.1.path)
    else {
        return Ok((Vec::new(), BTreeSet::new()));
    };
    let cap = state.limits().scan_cap;
    let found = state.snapshot.semantic_edges_from_source(
        source_hash,
        root.1.byte_range.start(),
        root.1.byte_range.end(),
        cap,
    );
    let Some(edges) = state.guard(found)? else {
        return Ok((Vec::new(), BTreeSet::new()));
    };

    let mut grouped: BTreeMap<(u64, u64), SiteAccumulator> = BTreeMap::new();
    let mut upgraded_ts = BTreeSet::new();

    for edge in edges {
        if state.stopped() {
            break;
        }
        if !is_verified_call_edge(&edge) || edge.source_file_hash != source_hash {
            continue;
        }
        process_edge(
            state,
            cache,
            root,
            root_file_idx,
            ts_sites,
            &edge,
            &mut grouped,
            &mut upgraded_ts,
        )?;
    }

    let mut results: Vec<ScipCalleeSite> = grouped
        .into_values()
        .map(|mut acc| {
            acc.targets.sort_by(|a, b| {
                (&a.definition.path, a.definition.byte_range.start())
                    .cmp(&(&b.definition.path, b.definition.byte_range.start()))
            });
            ScipCalleeSite {
                site: acc.site,
                targets: acc.targets,
            }
        })
        .collect();
    results.sort_by(|a, b| {
        (a.site.range.start(), a.site.range.end()).cmp(&(b.site.range.start(), b.site.range.end()))
    });
    Ok((results, upgraded_ts))
}

#[allow(clippy::too_many_arguments)]
fn process_edge(
    state: &mut State<'_, '_>,
    cache: &mut SemanticCache,
    root: &Root,
    root_file_idx: usize,
    ts_sites: &[StoredReference],
    edge: &StoredSemanticEdge,
    grouped: &mut BTreeMap<(u64, u64), SiteAccumulator>,
    upgraded_ts: &mut BTreeSet<usize>,
) -> Result<(), StoreError> {
    if state
        .request
        .language
        .is_some_and(|wanted| language_for_path(&root.1.path).is_some_and(|lang| lang != wanted))
    {
        return Ok(());
    }
    let ts_idx = ts_sites.iter().position(|ts_ref| {
        matches_ts_span(
            edge.source_start,
            edge.source_end,
            ts_ref.range,
            ts_ref.name_range,
        )
    });
    let target_hit = match (edge.target_file_hash, edge.target_start, edge.target_end) {
        (Some(th), Some(ts), Some(te)) => {
            let Some(hit) = resolve_target_hit(state, cache, edge, th, ts, te, ts_idx.is_some())?
            else {
                return Ok(());
            };
            Some(hit)
        }
        (None, None, None) => {
            if ts_idx.is_none() {
                return Ok(());
            }
            None
        }
        _ => return Ok(()),
    };

    let site_key = match ts_idx {
        Some(idx) => (ts_sites[idx].range.start(), ts_sites[idx].range.end()),
        None => (edge.source_start, edge.source_end),
    };

    if let std::collections::btree_map::Entry::Vacant(entry) = grouped.entry(site_key) {
        let Some(site) = build_site(state, root, root_file_idx, ts_sites, ts_idx, edge) else {
            return Ok(());
        };
        if let Some(idx) = ts_idx {
            upgraded_ts.insert(idx);
        }
        entry.insert(SiteAccumulator {
            site,
            targets: Vec::new(),
            seen_targets: BTreeSet::new(),
        });
    }

    if let (Some(hit), Some(acc)) = (target_hit, grouped.get_mut(&site_key))
        && acc.seen_targets.insert((
            hit.path.clone(),
            hit.byte_range.start(),
            hit.byte_range.end(),
        ))
    {
        acc.targets.push(verified_target(hit, &edge.extractor));
    }
    Ok(())
}

fn build_site(
    state: &mut State<'_, '_>,
    root: &Root,
    root_file_idx: usize,
    ts_sites: &[StoredReference],
    ts_idx: Option<usize>,
    edge: &StoredSemanticEdge,
) -> Option<CallSite> {
    if let Some(idx) = ts_idx {
        let location = Location {
            path: &root.1.path,
            hash: root.1.provenance.file_hash,
            extractor: &root.1.provenance.extractor,
            language: root.1.language,
        };
        let site = state
            .ground
            .site(location, &ts_sites[idx], Some(Enclosing::from(&root.1)))?;
        Some(upgraded_site(site, &edge.extractor))
    } else {
        ground_source_site(
            state,
            root_file_idx,
            edge.source_start,
            edge.source_end,
            &edge.extractor,
            Some(Enclosing::from(&root.1)),
        )
    }
}
