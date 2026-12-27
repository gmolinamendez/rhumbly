use super::LanguageCoverage;
use rhumbly_core::Language;
use std::collections::BTreeMap;

pub(crate) fn missing_in_scope(
    coverage: &BTreeMap<Language, LanguageCoverage>,
    language: Option<Language>,
) -> usize {
    coverage
        .iter()
        .filter(|(candidate, _)| language.is_none_or(|lang| lang == **candidate))
        .map(|(_, counts)| {
            counts
                .files
                .saturating_sub(counts.extracted + counts.failed)
        })
        .sum()
}

/// In-scope files with a partial current extraction.
pub(crate) fn partial_in_scope(
    coverage: &BTreeMap<Language, LanguageCoverage>,
    language: Option<Language>,
) -> usize {
    coverage
        .iter()
        .filter(|(candidate, _)| language.is_none_or(|lang| lang == **candidate))
        .map(|(_, counts)| counts.partial)
        .sum()
}
