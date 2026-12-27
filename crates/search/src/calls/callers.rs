use super::{
    CallSite, CallerGroup, CallerLink, CandidateTarget, DefinitionCount, Root,
    cost::{CompactCallersBudget, caller_cost, link_cost, site_minimum},
    count, folds_case, invocable,
    narrowing::{self, Owners, Selection, TargetCache, path_qualifier_allows},
    semantic::{
        SemanticCache,
        callers::{VerifiedIncoming, collect_scip_incoming},
        verified_target,
    },
    state::State,
};
use crate::symbols::SymbolHit;
use rhumbly_core::{Certainty, Language, RelativePath};
use rhumbly_store::{CallDefinition, CallReference, ReferenceScan, StoreError};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

mod path;
pub(super) use path::find_path;

type NodeKey = (RelativePath, i64, u32);
type NameKey = (String, Language);

#[derive(Default)]
struct Traversal {
    groups: BTreeMap<NodeKey, CallerGroup>,
    visited: BTreeSet<NodeKey>,
    counts: BTreeMap<NameKey, DefinitionCount>,
    scans: BTreeMap<NameKey, Rc<ReferenceScan>>,
    scanned: usize,
    targets: TargetCache,
    owners: Owners,
    semantic: SemanticCache,
    compact_budget: Option<CompactCallersBudget>,
}

enum IncomingMatch<'a> {
    Verified(Box<VerifiedIncoming>),
    Syntactic {
        row: &'a CallReference,
        policy: Selection<'a>,
    },
}

/// Walks incoming name-match links breadth-first, one pinned snapshot for every level.
pub(super) fn traverse(
    state: &mut State<'_, '_>,
    roots: &[Root],
    max_depth: usize,
) -> Result<Vec<CallerGroup>, StoreError> {
    let mut traversal = Traversal::default();
    if state.request.format == crate::BudgetFormat::Compact {
        let root_hits: Vec<SymbolHit> = roots.iter().map(|(_, hit)| hit.clone()).collect();
        traversal.compact_budget = Some(CompactCallersBudget::new(
            &root_hits,
            max_depth,
            state.request.all_candidates,
            state.request.snippet,
        ));
    }
    traversal
        .visited
        .extend(roots.iter().map(|(definition, _)| key(definition)));
    let mut frontier = Vec::new();
    for depth in 1..=max_depth {
        let layer = if depth == 1 { roots } else { &frontier };
        let mut next = Vec::new();
        for target in layer {
            if state.full() {
                break;
            }
            let mut ambiguity = None;
            traversal.incoming(state, target, |traversal, state, matched| {
                if state.full() {
                    return Ok(false);
                }
                // Once the output is full, further links are counted but not built.
                if !state.pack.admit(site_minimum(state.request.format)) {
                    return Ok(true);
                }
                let count = match ambiguity {
                    Some(count) => count,
                    None => match traversal.ambiguity(
                        state,
                        &target.0.symbol.name,
                        target.1.language,
                    )? {
                        Some(count) => *ambiguity.insert(count),
                        None => return Ok(false),
                    },
                };
                match matched {
                    IncomingMatch::Verified(item) => {
                        let candidate = verified_target(target.1.clone(), &item.extractor);
                        traversal.push_link(
                            state,
                            item.site,
                            item.caller,
                            candidate,
                            depth,
                            &mut next,
                            count,
                        );
                    }
                    IncomingMatch::Syntactic { row, policy } => {
                        traversal.link(state, row, target, depth, &mut next, (count, policy));
                    }
                }
                Ok(true)
            })?;
        }
        if state.pack.reason.is_some() {
            state.pack.uncounted |= depth < max_depth;
            break;
        }
        if next.is_empty() || state.timed_out {
            break;
        }
        if depth == max_depth {
            state.frontier_unexpanded = true;
        }
        frontier = next;
    }
    Ok(ordered(traversal.groups))
}

fn link_order(link: &CallerLink) -> (usize, Reverse<bool>, &RelativePath, u64, &RelativePath, u64) {
    (
        link.depth,
        Reverse(link.target.certainty == Certainty::VerifiedStatic),
        &link.site.path,
        link.site.range.start(),
        &link.target.definition.path,
        link.target.definition.byte_range.start(),
    )
}

fn first_link(group: &CallerGroup) -> (usize, Reverse<bool>, &RelativePath, u64) {
    let link = &group.links[0];
    (
        link.depth,
        Reverse(link.target.certainty == Certainty::VerifiedStatic),
        &link.site.path,
        link.site.range.start(),
    )
}

/// Orders links within groups, then groups by their first link.
fn ordered(groups: BTreeMap<NodeKey, CallerGroup>) -> Vec<CallerGroup> {
    let mut groups: Vec<_> = groups.into_values().collect();
    for group in &mut groups {
        group
            .links
            .sort_by(|a, b| link_order(a).cmp(&link_order(b)));
    }
    groups.sort_by(|a, b| first_link(a).cmp(&first_link(b)));
    groups
}

impl Traversal {
    fn incoming(
        &mut self,
        state: &mut State<'_, '_>,
        target: &Root,
        mut visit: impl FnMut(
            &mut Self,
            &mut State<'_, '_>,
            IncomingMatch<'_>,
        ) -> Result<bool, StoreError>,
    ) -> Result<(), StoreError> {
        let language = target.1.language;
        let name = target.0.symbol.name.as_str();
        let Some(scan) = self.scan(state, name, language)? else {
            return Ok(());
        };
        let (verified, upgraded_ts) =
            collect_scip_incoming(state, &mut self.semantic, target, &scan.sites)?;
        for item in verified {
            if state.stopped() || !visit(self, state, IncomingMatch::Verified(Box::new(item)))? {
                return Ok(());
            }
        }
        let mut matching = None;
        let mut attempted_lookup = false;
        for row in &scan.sites {
            if upgraded_ts.contains(&(
                row.path.clone(),
                row.reference.range.start(),
                row.reference.range.end(),
            )) {
                continue;
            }
            if state.worktree_scope.is_some_and(|files| {
                files
                    .binary_search_by(|file| file.path.cmp(&row.path))
                    .is_err()
            }) {
                continue;
            }
            let historical = target.0.extraction_id < 0 || row.extraction_id < 0;
            // The resolver compares a written class by its full name instead.
            let resolved = !historical && row.reference.receiver_class.is_some();
            if !resolved && !qualifier_matches(row, &target.0, folds_case(language)) {
                continue;
            }
            if state.stopped() {
                break;
            }
            let policy = if historical {
                narrowing::name_only(&row.reference, row.enclosing.as_ref())
            } else {
                if !attempted_lookup && narrowing::needs_definitions(&row.reference, language) {
                    attempted_lookup = true;
                    matching = self.targets.rows(state, name, language)?;
                }
                // An arity-only lookup can fall back to name links after hitting the memory cap.
                if matching.is_none() && narrowing::uses_receiver_evidence(&row.reference, language)
                {
                    break;
                }
                narrowing::narrow(
                    state,
                    &mut self.owners,
                    &row.reference,
                    &row.path,
                    language,
                    row.enclosing.as_ref(),
                    matching.as_deref(),
                )?
            };
            if policy.receiver_unknown() {
                state.note_unknown_receiver(row);
            }
            if policy.allows(&target.0)
                && !visit(self, state, IncomingMatch::Syntactic { row, policy })?
            {
                break;
            }
        }
        if language == Language::Rust
            && target.0.symbol.container.is_none()
            && let Some(overlay) = state.overlay
        {
            for alias in overlay.aliases(&target.0.symbol.path, name) {
                let Some(scan) = self.scan(state, &alias.spelling, language)? else {
                    break;
                };
                for row in scan.sites.iter().filter(|row| alias.matches(row)) {
                    let policy = narrowing::name_only(&row.reference, row.enclosing.as_ref());
                    if state.stopped()
                        || !visit(self, state, IncomingMatch::Syntactic { row, policy })?
                    {
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    }

    /// Reads the calls named `name` once per traversal, counting every examined row.
    fn scan(
        &mut self,
        state: &mut State<'_, '_>,
        name: &str,
        language: Language,
    ) -> Result<Option<Rc<ReferenceScan>>, StoreError> {
        let key = (name.to_owned(), language);
        if let Some(scan) = self.scans.get(&key) {
            return Ok(Some(Rc::clone(scan)));
        }
        let limits = state.limits();
        let remaining = limits.scan_cap.saturating_sub(self.scanned);
        if remaining == 0 {
            state.reasons.insert("scan_cap");
            return Ok(None);
        }
        let fetch = remaining.min(limits.candidate_cap + 1);
        let found = state
            .snapshot
            .references(name, folds_case(language), Some(language), fetch);
        let Some(mut scan) = state.guard(found)? else {
            return Ok(None);
        };
        if let Some(overlay) = state.overlay {
            overlay.merge(&mut scan, language, name, folds_case(language), fetch);
        }
        self.scanned += scan.examined;
        let cap_reason = if fetch > limits.candidate_cap {
            "candidate_cap"
        } else {
            "scan_cap"
        };
        state.note_lookup(scan.cap_hit, cap_reason, scan.omitted_paths, scan.invalid);
        scan.sites.truncate(limits.candidate_cap);
        let scan = Rc::new(scan);
        self.scans.insert(key, Rc::clone(&scan));
        Ok(Some(scan))
    }

    fn ambiguity(
        &mut self,
        state: &mut State<'_, '_>,
        name: &str,
        language: Language,
    ) -> Result<Option<DefinitionCount>, StoreError> {
        let key = (name.to_owned(), language);
        if let Some(&count) = self.counts.get(&key) {
            return Ok(Some(count));
        }
        let cap = state.limits().count_cap;
        let counted = state.snapshot.count_definitions(
            &invocable(name, folds_case(language)),
            Some(language),
            cap + 1,
        );
        let Some(length) = state.guard(counted)? else {
            return Ok(None);
        };
        let ambiguity = count(length, cap, false);
        self.counts.insert(key, ambiguity);
        Ok(Some(ambiguity))
    }

    fn link(
        &mut self,
        state: &mut State<'_, '_>,
        row: &CallReference,
        target: &Root,
        depth: usize,
        next: &mut Vec<Root>,
        (ambiguity, policy): (DefinitionCount, Selection<'_>),
    ) {
        let Some((site, hit)) = state.reference(row) else {
            return;
        };
        let caller = row.enclosing.clone().zip(hit);
        let candidate = policy.target(target.1.clone());
        self.push_link(state, site, caller, candidate, depth, next, ambiguity);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_link(
        &mut self,
        state: &mut State<'_, '_>,
        site: CallSite,
        caller: Option<(CallDefinition, SymbolHit)>,
        candidate: CandidateTarget,
        depth: usize,
        next: &mut Vec<Root>,
        ambiguity: DefinitionCount,
    ) {
        let node = caller.as_ref().map(|(def, _)| key(def));
        if self.node_cap_reached(state, node.as_ref()) {
            return;
        }
        let group_key = node.clone().unwrap_or_else(|| (site.path.clone(), -1, 0));
        let caller_hit = caller.as_ref().map(|(_, hit)| hit);
        // The caller's definition is serialized once per group, not once per link.
        let header = if self.groups.contains_key(&group_key) {
            0
        } else {
            caller_hit.map_or(0, |hit| caller_cost(state.request.format, hit))
        };
        let link = CallerLink {
            site,
            target: candidate,
            ambiguity,
            depth,
        };
        let cost = if let Some(budget) = self.compact_budget.as_ref() {
            budget.cost(&link, caller_hit)
        } else {
            header + link_cost(state.request.format, &link, caller_hit)
        };
        if !state.pack.offer(cost) {
            return;
        }
        if let Some(budget) = self.compact_budget.as_mut() {
            budget.record(&link, caller_hit);
        }
        self.groups
            .entry(group_key)
            .or_insert_with(|| CallerGroup {
                caller: caller_hit.cloned(),
                links: Vec::new(),
            })
            .links
            .push(link);
        if let (Some(node), Some((definition, hit))) = (node, caller)
            && self.visited.insert(node)
        {
            next.push((definition, hit));
        }
    }

    /// A new node past the node cap drops the link and records the cap.
    fn node_cap_reached(&self, state: &mut State<'_, '_>, node: Option<&NodeKey>) -> bool {
        let reached = node.is_some_and(|node| {
            !self.visited.contains(node) && self.visited.len() >= state.limits().node_cap
        });
        if reached {
            state.reasons.insert("node_cap");
            state.pack.dropped(1);
        }
        reached
    }
}

fn key(definition: &CallDefinition) -> NodeKey {
    (
        definition.symbol.path.clone(),
        definition.extraction_id,
        definition.ordinal,
    )
}

/// A path qualifier must name the target's container; other receivers cannot be compared.
fn qualifier_matches(reference: &CallReference, target: &CallDefinition, fold: bool) -> bool {
    path_qualifier_allows(
        reference.reference.receiver,
        reference.reference.qualifier.as_deref(),
        target.symbol.container.as_deref(),
        fold,
    )
}

#[cfg(test)]
#[path = "callers/tests.rs"]
mod tests;
