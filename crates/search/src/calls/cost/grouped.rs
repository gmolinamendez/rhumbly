//! Grouped compact-output byte charges for `callers` and `refs`.
//!
//! Compact output prints each file path once per section and each caller row once per
//! `(caller, target, evidence, depth)`. These trackers charge each heading, file line and row
//! header once and track bracketed minority evidence monotonically. The charge covers the printed
//! bytes in any order of discovery in which depths do not decrease, as in a breadth-first walk.

mod callees;
mod callers;
pub use callees::CompactCalleesBudget;
pub use callers::CompactCallersBudget;

use crate::{
    BudgetFormat, MAX_LIMIT,
    budget::digits,
    calls::{CallSite, CandidateTarget, DefinitionCount, cost::CANDIDATE_SAMPLE},
    impact::test_path,
    symbols::SymbolHit,
};
use rhumbly_core::{Certainty, RelativePath};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const COUNT_DIGITS: usize = 5;
const REFS_PROD_HEADING: usize = 2 * COUNT_DIGITS + " calls in  files  verified_static\n".len();
const REFS_TEST_HEADING: usize =
    2 * COUNT_DIGITS + "tests:  calls in  files  verified_static\n".len();
const TOP_LEVEL_LEN: usize = "(top level)".len();
const MORE_SUFFIX_LEN: usize = " (+ more)".len() + COUNT_DIGITS;

const _: () = assert!(MAX_LIMIT < 100_000);

pub(super) type DefId = (RelativePath, u64, u64, String);
pub(super) type SiteKey = (RelativePath, u64, u64);
pub(super) type TargetKey = (RelativePath, u64, String);
type RefsRowKey = (RelativePath, Option<String>, Certainty);

pub(super) fn def_id(hit: &SymbolHit) -> DefId {
    (
        hit.path.clone(),
        hit.byte_range.start(),
        hit.byte_range.end(),
        hit.qualified_name.clone(),
    )
}

pub(super) fn target_key(hit: &SymbolHit) -> TargetKey {
    (hit.path.clone(), hit.line, hit.qualified_name.clone())
}

pub(super) fn site_key(site: &CallSite) -> SiteKey {
    (site.path.clone(), site.range.start(), site.range.end())
}

/// Candidates of one name-only row. They are printed once one of them is not a queried
/// definition, so their bytes are held back until then.
#[derive(Default)]
pub(super) struct RowCandidates {
    seen: BTreeSet<DefId>,
    /// Longest `CANDIDATE_SAMPLE` candidates, which bound any sample.
    longest: Vec<usize>,
    bytes: usize,
    printed: bool,
}

impl RowCandidates {
    /// Bytes that one more candidate adds to the printed row.
    pub(super) fn cost(&self, candidate: &DefId, length: usize, queried: bool) -> usize {
        let added = self.added(candidate, length);
        match (self.printed, queried) {
            (true, _) => added,
            (false, true) => 0,
            (false, false) => " candidates: ".len() + self.bytes + added,
        }
    }

    pub(super) fn record(&mut self, candidate: DefId, length: usize, queried: bool) {
        self.bytes += self.added(&candidate, length);
        self.printed |= !queried;
        if !self.seen.insert(candidate) {
            return;
        }
        if self.longest.len() < CANDIDATE_SAMPLE {
            self.longest.push(length);
        } else if let Some(shortest) = self.longest.iter_mut().min() {
            *shortest = length.max(*shortest);
        }
    }

    fn added(&self, candidate: &DefId, length: usize) -> usize {
        if self.seen.contains(candidate) {
            return 0;
        }
        if self.seen.len() < CANDIDATE_SAMPLE {
            return ", ".len() + length;
        }
        let more = usize::from(self.seen.len() == CANDIDATE_SAMPLE) * MORE_SUFFIX_LEN;
        let shortest = self.longest.iter().copied().min().unwrap_or(0);
        more + length.saturating_sub(shortest)
    }
}

pub(super) fn compact_text(text: &str) -> usize {
    BudgetFormat::Compact.text_len(text)
}

pub(super) fn caller_len(caller: Option<&str>) -> usize {
    caller.map_or(TOP_LEVEL_LEN, compact_text)
}

pub(super) fn snippet_line_len(site: &CallSite) -> usize {
    "    ".len()
        + digits(site.line)
        + ":".len()
        + digits(site.column)
        + "  ".len()
        + BudgetFormat::Compact.snippet_len(&site.snippet)
        + "\n".len()
}

pub(super) fn target_text_len(hit: &SymbolHit) -> usize {
    compact_text(&hit.qualified_name)
        + " ".len()
        + compact_text(hit.path.as_str())
        + ":".len()
        + digits(hit.line)
}

/// The resolver as compact output names it. It is empty where the resolution already says how
/// Rhumbly made the link; JSON always has the resolver.
pub fn shown_resolver(target: &CandidateTarget) -> &str {
    match target.certainty {
        Certainty::VerifiedStatic => &target.resolver,
        _ => "",
    }
}

pub(super) fn evidence_text_len(target: &CandidateTarget) -> usize {
    let resolver = compact_text(shown_resolver(target));
    target.certainty.as_str().len()
        + " ".len()
        + target.resolution.len()
        + usize::from(resolver > 0)
        + resolver
}

pub(super) fn ambiguity_suffix_len(ambiguity: DefinitionCount) -> usize {
    if ambiguity.count <= 1 && !ambiguity.at_least {
        return 0;
    }
    let at_least = if ambiguity.at_least {
        "at least ".len()
    } else {
        0
    };
    ",  definitions share the name".len() + at_least + digits(ambiguity.count as u64)
}

/// Tracks running-maximum worst-case bracketed evidence bytes across any rendering order.
#[derive(Clone)]
pub(super) struct EvidenceTracker<K: Ord> {
    counts: BTreeMap<K, (usize, usize, usize)>,
    charged: usize,
}

impl<K: Ord> Default for EvidenceTracker<K> {
    fn default() -> Self {
        Self {
            counts: BTreeMap::new(),
            charged: 0,
        }
    }
}

impl<K: Ord> EvidenceTracker<K> {
    fn projected_worst(&self, key: &K, new_row: bool, bracket_len: usize) -> usize {
        let mut total = 0usize;
        let mut max_links = 0usize;
        let mut seen = false;
        let next_pair = |existing: &K, links: usize, rows: usize| {
            if existing == key {
                (links + 1, rows + usize::from(new_row))
            } else {
                (links, rows)
            }
        };
        for (existing, &(links, rows, blen)) in &self.counts {
            seen |= existing == key;
            let (links, rows) = next_pair(existing, links, rows);
            total += rows * blen;
            max_links = max_links.max(links);
        }
        if !seen {
            total += usize::from(new_row) * bracket_len;
            max_links = max_links.max(1);
        }
        let mut min_winner_saved = usize::MAX;
        for (existing, &(links, rows, blen)) in &self.counts {
            let (links, rows) = next_pair(existing, links, rows);
            if links == max_links {
                min_winner_saved = min_winner_saved.min(rows * blen);
            }
        }
        if !seen && max_links == 1 {
            min_winner_saved = min_winner_saved.min(usize::from(new_row) * bracket_len);
        }
        total.saturating_sub(min_winner_saved)
    }

    pub(super) fn delta(&self, key: &K, new_row: bool, bracket_len: usize) -> usize {
        self.projected_worst(key, new_row, bracket_len)
            .saturating_sub(self.charged)
    }

    pub(super) fn record(&mut self, key: K, new_row: bool, bracket_len: usize) {
        let needed = self.projected_worst(&key, new_row, bracket_len);
        let entry = self.counts.entry(key).or_insert((0, 0, bracket_len));
        entry.0 += 1;
        entry.1 += usize::from(new_row);
        self.charged = self.charged.max(needed);
    }
}

/// Incremental byte-budget tracker for grouped compact `rhumbly refs` output.
pub struct CompactRefsBudget {
    snippet: bool,
    has_prod: bool,
    has_test: bool,
    files: BTreeSet<RelativePath>,
    rows: BTreeSet<RefsRowKey>,
    evidence: EvidenceTracker<Certainty>,
}

impl CompactRefsBudget {
    /// Creates an empty tracker for compact `refs` output.
    pub fn new(snippet: bool) -> Self {
        Self {
            snippet,
            has_prod: false,
            has_test: false,
            files: BTreeSet::new(),
            rows: BTreeSet::new(),
            evidence: EvidenceTracker::default(),
        }
    }

    /// Additional bytes required to admit `site`.
    pub fn cost(&self, site: &CallSite) -> usize {
        let is_test = test_path(&site.path);
        let heading = if is_test {
            usize::from(!self.has_test) * REFS_TEST_HEADING
        } else {
            usize::from(!self.has_prod) * REFS_PROD_HEADING
        };
        let file =
            usize::from(!self.files.contains(&site.path)) * (compact_text(site.path.as_str()) + 1);
        let caller = site
            .enclosing
            .as_ref()
            .map(|enclosing| enclosing.qualified_name.clone());
        let certainty = site.provenance.certainty;
        let new_row = !self
            .rows
            .contains(&(site.path.clone(), caller.clone(), certainty));
        let bracket_len = "  []".len() + certainty.as_str().len();
        let brackets = self.evidence.delta(&certainty, new_row, bracket_len);
        let row_and_call = refs_row_cost(site, caller.as_deref(), new_row, self.snippet);
        heading + file + row_and_call + brackets
    }

    /// Commits `site` after it has been admitted to the budget.
    pub fn record(&mut self, site: &CallSite) {
        if test_path(&site.path) {
            self.has_test = true;
        } else {
            self.has_prod = true;
        }
        self.files.insert(site.path.clone());
        let caller = site
            .enclosing
            .as_ref()
            .map(|enclosing| enclosing.qualified_name.clone());
        let certainty = site.provenance.certainty;
        let new_row = self.rows.insert((site.path.clone(), caller, certainty));
        let bracket_len = "  []".len() + certainty.as_str().len();
        self.evidence.record(certainty, new_row, bracket_len);
    }
}

fn refs_row_cost(site: &CallSite, caller: Option<&str>, new_row: bool, snippet: bool) -> usize {
    if snippet {
        let header = usize::from(new_row) * ("  ".len() + caller_len(caller) + "\n".len());
        header + snippet_line_len(site)
    } else if new_row {
        "  ".len() + caller_len(caller) + ": ".len() + digits(site.line) + "\n".len()
    } else {
        ", ".len() + digits(site.line)
    }
}
