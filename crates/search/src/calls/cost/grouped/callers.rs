//! Incremental compact byte-budget tracker for grouped `rhumbly callers` output.

use super::{
    COUNT_DIGITS, DefId, EvidenceTracker, RowCandidates, SiteKey, TargetKey, ambiguity_suffix_len,
    caller_len, compact_text, def_id, evidence_text_len, shown_resolver, site_key,
    snippet_line_len, target_key, target_text_len,
};
use crate::{
    budget::digits,
    calls::{CallSite, CallerLink, cost::NAME_MATCH},
    impact::test_path,
    symbols::SymbolHit,
};
use rhumbly_core::{Certainty, RelativePath};
use std::collections::{BTreeMap, BTreeSet};

const LINKS_PROD_HEADING_BASE: usize = 2 * COUNT_DIGITS + " calls in  files  \n".len();
const LINKS_TEST_HEADING_BASE: usize = 2 * COUNT_DIGITS + "tests:  calls in  files  \n".len();
const NM_HEADING_BASE: usize = 2 * COUNT_DIGITS + "name only, not links:  calls in  files\n".len();
const NM_TEST_HEADING: usize = 2 * COUNT_DIGITS + "tests:  calls in  files\n".len();
const DEPTH_NOTE_LEN: usize =
    "note: a row at depth 2 or more is only as certain as the row it continues\n".len();

type EvidenceKey = (Certainty, &'static str, String);
type LinkRowKey = (RelativePath, Option<String>, TargetKey, EvidenceKey, usize);
type NmAllRowKey = (RelativePath, Option<String>, TargetKey, usize);
type NmRowKey = (RelativePath, Option<String>, usize, String);

/// Incremental byte-budget tracker for grouped compact `rhumbly callers` output.
pub struct CompactCallersBudget {
    show_target: bool,
    show_depth: bool,
    all_candidates: bool,
    snippet: bool,
    has_prod_links: bool,
    has_test_links: bool,
    has_deep_link: bool,
    charged_depth_note: bool,
    max_link_evidence: usize,
    has_nm: bool,
    has_test_nm: bool,
    max_nm_ambiguity: usize,
    link_files: BTreeSet<RelativePath>,
    nm_files: BTreeSet<RelativePath>,
    link_rows: BTreeSet<LinkRowKey>,
    link_evidence: EvidenceTracker<EvidenceKey>,
    resolved_sites: BTreeSet<SiteKey>,
    nm_all_rows: BTreeSet<NmAllRowKey>,
    nm_rows: BTreeMap<NmRowKey, RowCandidates>,
    /// The depth at which each name-only call was first reached, where it is listed.
    nm_depths: BTreeMap<SiteKey, usize>,
    queried: BTreeSet<DefId>,
}

impl CompactCallersBudget {
    /// Creates an empty tracker for compact `callers` output over `roots` at `depth`.
    pub fn new(roots: &[SymbolHit], depth: usize, all_candidates: bool, snippet: bool) -> Self {
        let show_depth = depth > 1;
        Self {
            show_target: roots.len() > 1 || show_depth,
            show_depth,
            all_candidates,
            snippet,
            has_prod_links: false,
            has_test_links: false,
            has_deep_link: false,
            charged_depth_note: false,
            max_link_evidence: 0,
            has_nm: false,
            has_test_nm: false,
            max_nm_ambiguity: 0,
            link_files: BTreeSet::new(),
            nm_files: BTreeSet::new(),
            link_rows: BTreeSet::new(),
            link_evidence: EvidenceTracker::default(),
            resolved_sites: BTreeSet::new(),
            nm_all_rows: BTreeSet::new(),
            nm_rows: BTreeMap::new(),
            nm_depths: BTreeMap::new(),
            queried: roots.iter().map(def_id).collect(),
        }
    }

    /// Additional bytes required to admit `link` in `caller`.
    pub fn cost(&self, link: &CallerLink, caller: Option<&SymbolHit>) -> usize {
        if link.target.resolution == NAME_MATCH {
            self.name_match_cost(link, caller)
        } else {
            self.link_cost(link, caller)
        }
    }

    /// Commits `link` after it has been admitted to the budget.
    pub fn record(&mut self, link: &CallerLink, caller: Option<&SymbolHit>) {
        if link.target.resolution == NAME_MATCH {
            self.record_name_match(link, caller);
        } else {
            self.record_link(link, caller);
        }
    }

    fn depth_note_delta(&self, is_deep_link: bool, is_nm: bool) -> usize {
        let triggers = !self.charged_depth_note
            && (self.has_deep_link || is_deep_link)
            && (self.has_nm || is_nm);
        usize::from(triggers) * DEPTH_NOTE_LEN
    }

    fn link_cost(&self, link: &CallerLink, caller: Option<&SymbolHit>) -> usize {
        let ev_len = evidence_text_len(&link.target);
        let heading = if test_path(&link.site.path) {
            usize::from(!self.has_test_links) * LINKS_TEST_HEADING_BASE
        } else {
            usize::from(!self.has_prod_links) * LINKS_PROD_HEADING_BASE
        } + ev_len.saturating_sub(self.max_link_evidence);
        let note = self.depth_note_delta(link.depth >= 2, false);
        let file = usize::from(!self.link_files.contains(&link.site.path))
            * (compact_text(link.site.path.as_str()) + 1);
        let caller_name = caller.map(|hit| hit.qualified_name.as_str());
        let (row_key, ev_key) = link_row_key(link, caller_name);
        let new_row = !self.link_rows.contains(&row_key);
        let brackets = self
            .link_evidence
            .delta(&ev_key, new_row, "  []".len() + ev_len);
        let row_show_depth = self.show_depth || link.depth > 1;
        let row_show_target = self.show_target || row_show_depth;
        let suffix = usize::from(row_show_target)
            * (" -> ".len() + target_text_len(&link.target.definition))
            + usize::from(row_show_depth) * (" depth ".len() + digits(link.depth as u64));
        heading
            + note
            + file
            + self.row_call_cost(&link.site, caller_name, new_row, suffix)
            + brackets
    }

    fn record_link(&mut self, link: &CallerLink, caller: Option<&SymbolHit>) {
        self.resolved_sites.insert(site_key(&link.site));
        if test_path(&link.site.path) {
            self.has_test_links = true;
        } else {
            self.has_prod_links = true;
        }
        self.has_deep_link |= link.depth >= 2;
        self.charged_depth_note |= self.has_deep_link && self.has_nm;
        let ev_len = evidence_text_len(&link.target);
        self.max_link_evidence = self.max_link_evidence.max(ev_len);
        self.link_files.insert(link.site.path.clone());
        let (row_key, ev_key) = link_row_key(link, caller.map(|hit| hit.qualified_name.as_str()));
        let new_row = self.link_rows.insert(row_key);
        self.link_evidence
            .record(ev_key, new_row, "  []".len() + ev_len);
    }

    fn name_match_cost(&self, link: &CallerLink, caller: Option<&SymbolHit>) -> usize {
        let skey = site_key(&link.site);
        if !self.all_candidates && self.resolved_sites.contains(&skey) {
            return 0;
        }
        let heading = usize::from(!self.has_nm) * NM_HEADING_BASE
            + usize::from(test_path(&link.site.path) && !self.has_test_nm) * NM_TEST_HEADING
            + ambiguity_suffix_len(link.ambiguity).saturating_sub(self.max_nm_ambiguity);
        let note = self.depth_note_delta(false, true);
        let file = usize::from(!self.nm_files.contains(&link.site.path))
            * (compact_text(link.site.path.as_str()) + 1);
        let caller_name = caller.map(|hit| hit.qualified_name.as_str());
        let row_and_call = if self.all_candidates {
            self.all_candidates_cost(link, caller_name)
        } else {
            self.collapsed_nm_cost(link, caller_name, &skey)
        };
        heading + note + file + row_and_call
    }

    fn all_candidates_cost(&self, link: &CallerLink, caller_name: Option<&str>) -> usize {
        let row_key = (
            link.site.path.clone(),
            caller_name.map(str::to_owned),
            target_key(&link.target.definition),
            link.depth,
        );
        let new_row = !self.nm_all_rows.contains(&row_key);
        let row_show_depth = self.show_depth || link.depth > 1;
        let suffix = " candidate: ".len()
            + target_text_len(&link.target.definition)
            + usize::from(row_show_depth) * (" depth ".len() + digits(link.depth as u64));
        self.row_call_cost(&link.site, caller_name, new_row, suffix)
    }

    fn collapsed_nm_cost(
        &self,
        link: &CallerLink,
        caller_name: Option<&str>,
        site: &SiteKey,
    ) -> usize {
        let listed = self.nm_depths.get(site).copied();
        let depth = listed.unwrap_or(link.depth);
        let row = self.nm_rows.get(&nm_row_key(link, caller_name, depth));
        let shown = self.show_depth || depth > 1;
        let suffix = usize::from(shown) * (" depth ".len() + digits(depth as u64));
        let call = if listed.is_some() {
            0
        } else {
            self.row_call_cost(&link.site, caller_name, row.is_none(), suffix)
        };
        let candidate = def_id(&link.target.definition);
        let queried = self.queried.contains(&candidate);
        let length = target_text_len(&link.target.definition);
        call + row
            .unwrap_or(&RowCandidates::default())
            .cost(&candidate, length, queried)
    }

    fn record_name_match(&mut self, link: &CallerLink, caller: Option<&SymbolHit>) {
        let skey = site_key(&link.site);
        if !self.all_candidates && self.resolved_sites.contains(&skey) {
            return;
        }
        self.has_nm = true;
        self.has_test_nm |= test_path(&link.site.path);
        self.charged_depth_note |= self.has_deep_link && self.has_nm;
        self.max_nm_ambiguity = self
            .max_nm_ambiguity
            .max(ambiguity_suffix_len(link.ambiguity));
        self.nm_files.insert(link.site.path.clone());
        let caller_name = caller.map(|hit| hit.qualified_name.as_str());
        if self.all_candidates {
            self.nm_all_rows.insert((
                link.site.path.clone(),
                caller_name.map(str::to_owned),
                target_key(&link.target.definition),
                link.depth,
            ));
            return;
        }
        let depth = *self.nm_depths.entry(skey).or_insert(link.depth);
        let candidate = def_id(&link.target.definition);
        let queried = self.queried.contains(&candidate);
        self.nm_rows
            .entry(nm_row_key(link, caller_name, depth))
            .or_default()
            .record(candidate, target_text_len(&link.target.definition), queried);
    }

    fn row_call_cost(
        &self,
        site: &CallSite,
        caller_name: Option<&str>,
        new_row: bool,
        suffix_len: usize,
    ) -> usize {
        if self.snippet {
            let header = usize::from(new_row)
                * ("  ".len() + caller_len(caller_name) + suffix_len + "\n".len());
            header + snippet_line_len(site)
        } else if new_row {
            "  ".len()
                + caller_len(caller_name)
                + ": ".len()
                + digits(site.line)
                + suffix_len
                + "\n".len()
        } else {
            ", ".len() + digits(site.line)
        }
    }
}

fn nm_row_key(link: &CallerLink, caller_name: Option<&str>, depth: usize) -> NmRowKey {
    (
        link.site.path.clone(),
        caller_name.map(str::to_owned),
        depth,
        link.site.name.clone(),
    )
}

fn link_row_key(link: &CallerLink, caller_name: Option<&str>) -> (LinkRowKey, EvidenceKey) {
    let ev_key = (
        link.target.certainty,
        link.target.resolution,
        shown_resolver(&link.target).to_owned(),
    );
    let row_key = (
        link.site.path.clone(),
        caller_name.map(str::to_owned),
        target_key(&link.target.definition),
        ev_key.clone(),
        link.depth,
    );
    (row_key, ev_key)
}
