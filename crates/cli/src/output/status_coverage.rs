use super::escaped;
use rhumbly_core::RelativePath;
use rhumbly_index::{StatusCoverage, StatusLanguageCoverage};
use serde::Serialize;
use std::fmt::Write;

#[derive(Serialize)]
pub(super) struct CoverageFields<'a> {
    languages: Vec<LanguageFields>,
    manifests: &'a [RelativePath],
    manifests_truncated: bool,
}

#[derive(Serialize)]
struct LanguageFields {
    language: &'static str,
    extractor: Option<&'static str>,
    indexed_files: usize,
    extracted_files: usize,
    partial_files: usize,
    symbols: u64,
    references: u64,
    skipped_files: usize,
    unsupported_files: usize,
    error_files: usize,
}

impl<'a> From<&'a StatusCoverage> for CoverageFields<'a> {
    fn from(coverage: &'a StatusCoverage) -> Self {
        Self {
            languages: coverage
                .languages
                .iter()
                .map(LanguageFields::from)
                .collect(),
            manifests: &coverage.manifests,
            manifests_truncated: coverage.manifests_truncated,
        }
    }
}

impl From<&StatusLanguageCoverage> for LanguageFields {
    fn from(row: &StatusLanguageCoverage) -> Self {
        Self {
            language: row.language,
            extractor: row.extractor,
            indexed_files: row.counts.indexed_files,
            extracted_files: row.counts.extracted_files,
            partial_files: row.counts.partial_files,
            symbols: row.counts.symbols,
            references: row.counts.references,
            skipped_files: row.skipped_files,
            unsupported_files: row.unsupported_files,
            error_files: row.counts.error_files,
        }
    }
}

pub(super) fn compact(fields: &CoverageFields<'_>) -> String {
    let mut output = String::from("\ncoverage:");
    if fields.languages.is_empty() {
        output.push_str(" no published generation");
    }
    for row in &fields.languages {
        let _ = write!(
            output,
            "\n  {}  {}  {} indexed  {} extracted  {} partial  {} symbols  {} references  {} skipped  {} unsupported  {} errors",
            row.language,
            row.extractor.unwrap_or("-"),
            row.indexed_files,
            row.extracted_files,
            row.partial_files,
            row.symbols,
            row.references,
            row.skipped_files,
            row.unsupported_files,
            row.error_files,
        );
    }
    let truncation = if fields.manifests_truncated {
        " (truncated)"
    } else {
        ""
    };
    let _ = write!(
        output,
        "\n  manifests: {}{truncation}",
        fields.manifests.len()
    );
    for path in fields.manifests {
        let _ = write!(output, "\n    {}", escaped(path.as_str()));
    }
    output
}
