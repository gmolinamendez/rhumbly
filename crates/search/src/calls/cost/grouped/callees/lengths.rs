//! Compact byte-length helpers for `CompactCalleesBudget`.

use super::super::{compact_text, shown_resolver, snippet_line_len};
use crate::{
    budget::digits,
    calls::{CallSite, Callee, CandidateTarget},
};
use rhumbly_core::Certainty;

pub(super) type EvidenceKey = (Certainty, &'static str, String);

pub(super) fn expected_targets(callee: &Callee) -> usize {
    callee
        .total
        .count
        .saturating_sub(callee.targets_excluded_narrowing)
        .saturating_sub(callee.targets_excluded_stale)
}

pub(super) fn evidence_key(target: &CandidateTarget) -> EvidenceKey {
    (
        target.certainty,
        target.resolution,
        shown_resolver(target).to_owned(),
    )
}

pub(super) fn row_call_cost(
    site: &CallSite,
    label: usize,
    new_row: bool,
    suffix: usize,
    snippet: bool,
) -> usize {
    if snippet {
        usize::from(new_row) * (label + suffix + 1) + snippet_line_len(site)
    } else if new_row {
        label + " at ".len() + digits(site.line) + suffix + 1
    } else {
        2 + digits(site.line)
    }
}

pub(super) fn target_label_len(target: &CandidateTarget) -> usize {
    "  ".len()
        + compact_text(&target.definition.qualified_name)
        + 1
        + digits(target.definition.line)
}

pub(super) fn missing_len(n: usize, at_least: bool) -> usize {
    match more_text_len(n, at_least) {
        0 => 0,
        text => text + "   targets".len(),
    }
}

/// `+N more`, `+at least N more`, or `maybe more` for a lower bound without a known rest.
fn more_text_len(more: usize, at_least: bool) -> usize {
    match (more, at_least) {
        (0, false) => 0,
        (0, true) => "maybe more".len(),
        (more, _) => {
            "+ more".len() + usize::from(at_least) * "at least ".len() + digits(more as u64)
        }
    }
}

pub(super) fn stale_len(n: usize) -> usize {
    if n == 0 {
        0
    } else {
        "   changed since the index".len() + digits(n as u64)
    }
}

pub(super) fn more_len(more: usize, at_least: bool, line: bool) -> usize {
    match more_text_len(more, at_least) {
        0 => 0,
        text if line => text + "    \n".len(),
        text => text + " ()".len(),
    }
}

pub(super) fn no_target_reason_len(narrowed: usize, stale: usize) -> usize {
    match (narrowed, stale) {
        (0, 0) => 0,
        (n, 0) => "   ruled out by the receiver".len() + digits(n as u64),
        (0, s) => stale_len(s),
        (n, s) => {
            "   ruled out by the receiver,  changed since the index".len()
                + digits(n as u64)
                + digits(s as u64)
        }
    }
}

/// `  N candidates`, printed instead of a sample when many definitions share the name.
pub(super) fn candidate_count_len(count: usize, at_least: bool) -> usize {
    "   candidates".len() + usize::from(at_least) * "at least ".len() + digits(count as u64)
}
