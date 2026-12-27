//! Incremental compact byte-budget tracker for grouped `rhumbly callees` output.

mod lengths;

use super::{
    COUNT_DIGITS, DefId, EvidenceTracker, TargetKey, compact_text, def_id, evidence_text_len,
    snippet_line_len, target_key, target_text_len,
};
use crate::{
    budget::digits,
    calls::{
        Callee, CandidateTarget,
        cost::{CANDIDATE_SAMPLE, NAME_MATCH},
    },
};
use lengths::{
    EvidenceKey, candidate_count_len, evidence_key, expected_targets, missing_len, more_len,
    no_target_reason_len, row_call_cost, stale_len, target_label_len,
};
use rhumbly_core::RelativePath;
use std::collections::{BTreeMap, BTreeSet};

const LINKS_HEADING_BASE: usize = COUNT_DIGITS + 14 + " calls to  definitions in  files  \n".len();
const NM_HEADING_BASE: usize = 2 * COUNT_DIGITS + "name only, not links:  calls to  names\n".len();
const NO_TARGET_HEADING_BASE: usize =
    2 * COUNT_DIGITS + "no listed target, definitions of the name exist:  calls to  names\n".len();
const UNRESOLVED_HEADING_BASE: usize =
    COUNT_DIGITS + "no callable target found in the index ( calls):\n".len();

type LinkRowKey = (TargetKey, EvidenceKey, usize, bool, usize);
type NmRowKey = (String, Vec<TargetKey>, usize, bool, usize);
type NoTargetRowKey = (String, usize, usize);

#[derive(Default)]
struct DefBudget {
    has_links: bool,
    max_link_evidence: usize,
    link_files: BTreeSet<RelativePath>,
    link_rows: BTreeSet<LinkRowKey>,
    link_evidence: EvidenceTracker<EvidenceKey>,
    has_nm: bool,
    nm_rows: BTreeSet<NmRowKey>,
    has_no_target: bool,
    no_target_rows: BTreeSet<NoTargetRowKey>,
    has_unresolved: bool,
    unresolved_counts: BTreeMap<String, usize>,
}

/// Incremental byte-budget tracker for grouped compact `rhumbly callees` output.
pub struct CompactCalleesBudget {
    all_candidates: bool,
    snippet: bool,
    defs: BTreeMap<DefId, DefBudget>,
}

impl CompactCalleesBudget {
    /// Creates an empty tracker for compact `callees` output.
    pub fn new(all_candidates: bool, snippet: bool) -> Self {
        Self {
            all_candidates,
            snippet,
            defs: BTreeMap::new(),
        }
    }

    /// Additional bytes required to admit `callee`.
    pub fn cost(&self, callee: &Callee) -> usize {
        let empty = DefBudget::default();
        let def = self.defs.get(&def_id(&callee.definition)).unwrap_or(&empty);
        links_cost(def, callee, self.snippet)
            + nm_cost(def, callee, self.all_candidates, self.snippet)
            + no_target_cost(def, callee, self.snippet)
            + unresolved_cost(def, callee, self.snippet)
    }

    /// Commits `callee` after it has been admitted to the budget.
    pub fn record(&mut self, callee: &Callee) {
        let all_candidates = self.all_candidates;
        let def = self.defs.entry(def_id(&callee.definition)).or_default();
        record_links(def, callee);
        if let Some((row_key, ..)) = nm_row(callee, all_candidates) {
            def.has_nm = true;
            def.nm_rows.insert(row_key);
        }
        if callee.targets.is_empty() && !callee.unresolved {
            def.has_no_target = true;
            def.no_target_rows.insert((
                callee.site.name.clone(),
                callee.targets_excluded_narrowing,
                callee.targets_excluded_stale,
            ));
        } else if callee.targets.is_empty() && callee.unresolved {
            def.has_unresolved = true;
            *def.unresolved_counts
                .entry(callee.site.name.clone())
                .or_insert(0) += 1;
        }
    }
}

fn links_cost(def: &DefBudget, callee: &Callee, snippet: bool) -> usize {
    let links: Vec<&CandidateTarget> = callee
        .targets
        .iter()
        .filter(|t| t.resolution != NAME_MATCH)
        .collect();
    if links.is_empty() {
        return 0;
    }
    let missing = expected_targets(callee).saturating_sub(callee.targets.len());
    let stale = callee.targets_excluded_stale;
    let suffix_len = missing_len(missing, callee.total.at_least) + stale_len(stale);
    let mut total = usize::from(!def.has_links) * LINKS_HEADING_BASE;
    let mut max_ev = def.max_link_evidence;
    let mut new_files: Vec<&RelativePath> = Vec::new();
    let mut new_rows: Vec<LinkRowKey> = Vec::new();
    let mut ev_tracker = def.link_evidence.clone();

    for target in links {
        let ev_len = evidence_text_len(target);
        max_ev = max_ev.max(ev_len);
        let path = &target.definition.path;
        if !def.link_files.contains(path) && !new_files.contains(&path) {
            total += compact_text(path.as_str()).max("(same file)".len()) + 1;
            new_files.push(path);
        }
        let ev_key = evidence_key(target);
        let row_key = (
            target_key(&target.definition),
            ev_key.clone(),
            missing,
            callee.total.at_least,
            stale,
        );
        let new_row = !def.link_rows.contains(&row_key) && !new_rows.contains(&row_key);
        if new_row {
            new_rows.push(row_key);
        }
        let label = target_label_len(target);
        total += row_call_cost(&callee.site, label, new_row, suffix_len, snippet);
        let blen = "  []".len() + ev_len;
        total += ev_tracker.delta(&ev_key, new_row, blen);
        ev_tracker.record(ev_key, new_row, blen);
    }
    total + max_ev.saturating_sub(def.max_link_evidence)
}

fn record_links(def: &mut DefBudget, callee: &Callee) {
    let missing = expected_targets(callee).saturating_sub(callee.targets.len());
    let stale = callee.targets_excluded_stale;
    for target in callee.targets.iter().filter(|t| t.resolution != NAME_MATCH) {
        def.has_links = true;
        let ev_len = evidence_text_len(target);
        def.max_link_evidence = def.max_link_evidence.max(ev_len);
        def.link_files.insert(target.definition.path.clone());
        let ev_key = evidence_key(target);
        let row_key = (
            target_key(&target.definition),
            ev_key.clone(),
            missing,
            callee.total.at_least,
            stale,
        );
        let new_row = def.link_rows.insert(row_key);
        def.link_evidence
            .record(ev_key, new_row, "  []".len() + ev_len);
    }
}

fn nm_cost(def: &DefBudget, callee: &Callee, all_candidates: bool, snippet: bool) -> usize {
    let Some((row_key, shown, more, at_least)) = nm_row(callee, all_candidates) else {
        return 0;
    };
    let heading = usize::from(!def.has_nm) * NM_HEADING_BASE;
    let new_row = !def.nm_rows.contains(&row_key);
    let label = "  ".len() + compact_text(&callee.site.name);
    let stale = stale_len(callee.targets_excluded_stale);
    if all_candidates {
        let extra: usize = shown
            .iter()
            .map(|t| "    candidate: ".len() + target_text_len(&t.definition) + 1)
            .sum::<usize>()
            + more_len(more, at_least, true);
        return heading
            + row_call_cost(&callee.site, label, new_row, stale, snippet)
            + usize::from(new_row) * extra;
    }
    if shown.is_empty() {
        let suffix = candidate_count_len(more, at_least) + stale;
        return heading + row_call_cost(&callee.site, label, new_row, suffix, snippet);
    }
    let cands = "  candidates: ".len()
        + shown
            .iter()
            .map(|t| target_text_len(&t.definition))
            .sum::<usize>()
        + shown.len().saturating_sub(1) * 2
        + more_len(more, at_least, false)
        + stale;
    heading + row_call_cost(&callee.site, label, new_row, cands, snippet)
}

fn nm_row(
    callee: &Callee,
    all_candidates: bool,
) -> Option<(NmRowKey, Vec<&CandidateTarget>, usize, bool)> {
    let links = callee
        .targets
        .iter()
        .filter(|t| t.resolution != NAME_MATCH)
        .count();
    if !all_candidates && links > 0 {
        return None;
    }
    let mut shown: Vec<&CandidateTarget> = callee
        .targets
        .iter()
        .filter(|t| t.resolution == NAME_MATCH)
        .collect();
    if shown.is_empty() {
        return None;
    }
    if !all_candidates && expected_targets(callee) > CANDIDATE_SAMPLE {
        shown.clear();
    }
    let more = expected_targets(callee).saturating_sub(links + shown.len());
    let at_least = callee.total.at_least;
    let keys = shown.iter().map(|t| target_key(&t.definition)).collect();
    let row_key = (
        callee.site.name.clone(),
        keys,
        more,
        at_least,
        callee.targets_excluded_stale,
    );
    Some((row_key, shown, more, at_least))
}

fn no_target_cost(def: &DefBudget, callee: &Callee, snippet: bool) -> usize {
    if callee.unresolved || !callee.targets.is_empty() {
        return 0;
    }
    let (narrowed, stale) = (
        callee.targets_excluded_narrowing,
        callee.targets_excluded_stale,
    );
    let new_row = !def
        .no_target_rows
        .contains(&(callee.site.name.clone(), narrowed, stale));
    let label = "  ".len() + compact_text(&callee.site.name);
    let reason = no_target_reason_len(narrowed, stale);
    usize::from(!def.has_no_target) * NO_TARGET_HEADING_BASE
        + row_call_cost(&callee.site, label, new_row, reason, snippet)
}

fn unresolved_cost(def: &DefBudget, callee: &Callee, snippet: bool) -> usize {
    if !callee.unresolved || !callee.targets.is_empty() {
        return 0;
    }
    let heading = usize::from(!def.has_unresolved)
        * (UNRESOLVED_HEADING_BASE + usize::from(!snippet) * " ".len());
    let prev = def
        .unresolved_counts
        .get(&callee.site.name)
        .copied()
        .unwrap_or(0);
    let entry = if snippet {
        usize::from(prev == 0) * ("  ".len() + compact_text(&callee.site.name) + 1)
            + snippet_line_len(&callee.site)
    } else {
        match prev {
            0 => {
                usize::from(!def.unresolved_counts.is_empty()) * 2 + compact_text(&callee.site.name)
            }
            1 => " x".len() + digits(2),
            n => digits((n + 1) as u64).saturating_sub(digits(n as u64)),
        }
    };
    heading + entry
}
