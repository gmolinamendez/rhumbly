//! Call-site truth: static references to method symbols that SCIP also defines in the repository.
use super::{
    labels::{Excluded, location, read_document},
    sample::Groups,
};
use crate::scip::{Document, Occurrence, Positions};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const DEFINITION: u64 = 0x1;
const IMPORT: u64 = 0x2;
pub(super) const MAX_CALL_SITES: usize = 100;

/// Collects non-definition, non-import references to callable targets in one document.
pub(super) fn collect<'a>(
    checkout: &Path,
    document: &Document<'a>,
    callable: &BTreeMap<&str, String>,
    groups: &mut Groups<'a>,
    partial: &mut BTreeSet<String>,
    excluded: &mut Excluded,
) {
    let references = references(document, callable);
    if references.is_empty() {
        return;
    }
    let text = match read_document(checkout, document.relative_path) {
        Ok(text) => text,
        Err(reason) => {
            *excluded.entry(call_reason(reason)).or_default() += references.len();
            partial.extend(references.into_iter().map(|(name, _)| name.to_owned()));
            return;
        }
    };
    let positions = Positions::new(&text);
    for (name, occurrence) in references {
        match location(document, &positions, occurrence) {
            Ok(span) => {
                let spans = groups.entry(name.to_owned()).or_default();
                // A 101st unique site is enough to exclude the entire target.
                if spans.len() <= MAX_CALL_SITES {
                    spans.insert(span);
                }
            }
            Err(reason) => {
                *excluded.entry(call_reason(reason)).or_default() += 1;
                partial.insert(name.to_owned());
            }
        }
    }
}

/// Non-definition, non-import occurrences of callable targets, with the target name.
fn references<'a, 'd, 'c>(
    document: &'d Document<'a>,
    callable: &'c BTreeMap<&str, String>,
) -> Vec<(&'c str, &'d Occurrence<'a>)> {
    document
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.symbol_roles & (DEFINITION | IMPORT) == 0)
        .filter_map(|occurrence| {
            callable
                .get(occurrence.symbol)
                .map(|name| (name.as_str(), occurrence))
        })
        .collect()
}

/// Drops targets with too many sites and targets with any excluded site, and counts them.
/// A target missing a site would score a correct call as a false positive.
pub(super) fn retain_complete(
    groups: &mut Groups<'_>,
    partial: &BTreeSet<String>,
    excluded: &mut Excluded,
) {
    groups.retain(|name, spans| {
        if partial.contains(name) {
            *excluded.entry("call_partial_target").or_default() += 1;
            false
        } else if spans.len() > MAX_CALL_SITES {
            *excluded.entry("too_many_call_sites").or_default() += 1;
            false
        } else {
            true
        }
    });
}

fn call_reason(reason: &'static str) -> &'static str {
    match reason {
        "missing_file" => "call_missing_file",
        "unreadable" => "call_unreadable",
        "invalid_range" => "call_invalid_range",
        "ambiguous_encoding" => "call_ambiguous_encoding",
        _ => "call_invalid_symbol",
    }
}
