//! Per-query sufficient statistics for micro and macro scores.
use crate::{Kind, Output, Span};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

pub(crate) type Scores = BTreeMap<&'static str, Ratio>;
type Intervals<'a> = BTreeMap<&'a str, Vec<Range<usize>>>;

#[derive(Clone, Copy)]
pub(crate) struct Ratio {
    pub(crate) numerator: usize,
    pub(crate) denominator: usize,
    empty_is_perfect: bool,
}

impl Ratio {
    pub(crate) fn value(self) -> f64 {
        if self.denominator == 0 {
            f64::from(self.empty_is_perfect)
        } else {
            self.numerator as f64 / self.denominator as f64
        }
    }
}

pub(crate) fn score(kind: Kind, truth: &[Span], output: Option<&Output>) -> Scores {
    let spans = output.map_or(&[][..], |output| output.spans.as_slice());
    let mut scores = match kind {
        Kind::Context => context(truth, spans, output.is_none()),
        Kind::Definition => definition(truth, spans),
        Kind::Callers => callers(truth, spans, output.is_none()),
        Kind::CallSites => call_sites(truth, spans, output.is_none()),
    };
    scores.insert(
        "emitted_bytes",
        ratio(output.map_or(0, |output| output.emitted_bytes), 1),
    );
    scores
}

fn context(truth: &[Span], spans: &[Span], failed: bool) -> Scores {
    let returned = unions(spans);
    let relevant = unions(truth);
    let unique_truth = truth.iter().collect::<BTreeSet<_>>();
    let recalled_spans = unique_truth
        .iter()
        .filter(|span| covered(span, &returned) >= (span.end_byte - span.start_byte).div_ceil(2))
        .count();
    let recalled_files = relevant
        .keys()
        .filter(|path| returned.contains_key(**path))
        .count();
    let precise_bytes = relevant
        .iter()
        .map(|(path, ranges)| {
            returned
                .get(path)
                .map_or(0, |results| intersection_bytes(ranges, results))
        })
        .sum();
    let returned_bytes = returned.values().flatten().map(Range::len).sum();
    let expected_bytes = relevant.values().flatten().map(Range::len).sum::<usize>();
    let both_empty = truth.is_empty() && spans.is_empty();
    BTreeMap::from([
        (
            "context_span_recall",
            retrieval_ratio(recalled_spans, unique_truth.len(), failed, both_empty),
        ),
        (
            "context_file_recall",
            retrieval_ratio(recalled_files, relevant.len(), failed, both_empty),
        ),
        (
            "context_byte_precision",
            retrieval_ratio(
                precise_bytes,
                if failed {
                    expected_bytes
                } else {
                    returned_bytes
                },
                failed,
                both_empty,
            ),
        ),
    ])
}

fn definition(truth: &[Span], spans: &[Span]) -> Scores {
    let hit = |limit| {
        spans.iter().take(limit).any(|span| {
            truth.iter().any(|label| {
                span.path == label.path
                    && span.start_byte < label.end_byte
                    && label.start_byte < span.end_byte
            })
        })
    };
    BTreeMap::from([
        ("definition_hit_at_1", ratio(usize::from(hit(1)), 1)),
        ("definition_hit_at_5", ratio(usize::from(hit(5)), 1)),
    ])
}

fn caller_pairs(spans: &[Span]) -> BTreeSet<(&str, &str)> {
    spans
        .iter()
        .filter_map(|span| Some((span.path.as_str(), span.enclosing_symbol.as_deref()?)))
        .collect()
}

fn callers(truth: &[Span], spans: &[Span], failed: bool) -> Scores {
    let expected = caller_pairs(truth);
    let returned = caller_pairs(spans);
    let unmatched = spans
        .iter()
        .filter(|span| span.enclosing_symbol.is_none())
        .count();
    let returned_count = if failed {
        expected.len().max(1)
    } else {
        returned.len() + unmatched
    };
    let matched = expected.intersection(&returned).count();
    let both_empty = expected.is_empty() && returned_count == 0;
    BTreeMap::from([
        (
            "callers_precision",
            retrieval_ratio(matched, returned_count, failed, both_empty),
        ),
        (
            "callers_recall",
            retrieval_ratio(matched, expected.len(), failed, both_empty),
        ),
        (
            "callers_f1",
            retrieval_ratio(
                2 * matched,
                returned_count + expected.len(),
                failed,
                both_empty,
            ),
        ),
    ])
}

/// Scores returned spans against truth spans by byte overlap in the same file.
fn call_sites(truth: &[Span], spans: &[Span], failed: bool) -> Scores {
    let overlaps = |left: &Span, right: &Span| {
        left.path == right.path
            && left.start_byte < right.end_byte
            && right.start_byte < left.end_byte
    };
    let matched = spans
        .iter()
        .filter(|span| truth.iter().any(|label| overlaps(span, label)))
        .count();
    let recalled = truth
        .iter()
        .filter(|label| spans.iter().any(|span| overlaps(span, label)))
        .count();
    let returned_count = if failed {
        truth.len().max(1)
    } else {
        spans.len()
    };
    let both_empty = truth.is_empty() && returned_count == 0;
    BTreeMap::from([
        (
            "call_site_precision",
            retrieval_ratio(matched, returned_count, failed, both_empty),
        ),
        (
            "call_site_recall",
            retrieval_ratio(recalled, truth.len(), failed, both_empty),
        ),
        (
            "call_site_f1",
            f1(
                matched,
                recalled,
                returned_count,
                truth.len(),
                failed,
                both_empty,
            ),
        ),
    ])
}

/// Harmonic mean 2PR/(P+R) of P = matched/returned and R = recalled/truth.
fn f1(
    matched: usize,
    recalled: usize,
    returned: usize,
    truth: usize,
    failed: bool,
    both_empty: bool,
) -> Ratio {
    retrieval_ratio(
        2 * matched * recalled,
        matched * truth + recalled * returned,
        failed,
        both_empty,
    )
}

fn ratio(numerator: usize, denominator: usize) -> Ratio {
    Ratio {
        numerator,
        denominator,
        empty_is_perfect: false,
    }
}

fn retrieval_ratio(numerator: usize, denominator: usize, failed: bool, both_empty: bool) -> Ratio {
    if failed {
        return ratio(0, denominator.max(1));
    }
    Ratio {
        numerator,
        denominator,
        empty_is_perfect: both_empty,
    }
}

fn unions(spans: &[Span]) -> Intervals<'_> {
    let mut files: Intervals<'_> = BTreeMap::new();
    for span in spans {
        files
            .entry(&span.path)
            .or_default()
            .push(span.start_byte..span.end_byte);
    }
    for ranges in files.values_mut() {
        ranges.sort_unstable_by_key(|range| (range.start, range.end));
        let mut merged: Vec<Range<usize>> = Vec::new();
        for range in ranges.drain(..) {
            if let Some(last) = merged.last_mut().filter(|last| last.end >= range.start) {
                last.end = last.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        *ranges = merged;
    }
    files
}

fn covered(span: &Span, intervals: &Intervals<'_>) -> usize {
    intervals.get(span.path.as_str()).map_or(0, |ranges| {
        let expected = span.start_byte..span.end_byte;
        intersection_bytes(std::slice::from_ref(&expected), ranges)
    })
}

fn intersection_bytes(left: &[Range<usize>], right: &[Range<usize>]) -> usize {
    let (mut first, mut second, mut overlap) = (0, 0, 0);
    while let (Some(left), Some(right)) = (left.get(first), right.get(second)) {
        overlap += left
            .end
            .min(right.end)
            .saturating_sub(left.start.max(right.start));
        if left.end <= right.end {
            first += 1;
        } else {
            second += 1;
        }
    }
    overlap
}

#[cfg(test)]
mod tests;
