use rhumbly_core::{Language, RelativePath};
use rhumbly_store::{ExtractionCoverage, PublishedSnapshot, Store, StoreError};
use rhumbly_workspace::{ManifestDiscovery, WalkedFile, discover_manifests};
use std::collections::BTreeMap;

/// Structural extraction coverage for a published language or the unsupported bucket.
#[derive(Debug)]
pub struct StatusLanguageCoverage {
    /// Stable language label, or "unsupported" for paths without an extractor.
    pub language: &'static str,
    /// Versioned extractor ID, when supported.
    pub extractor: Option<&'static str>,
    /// File and fact counts.
    pub counts: ExtractionCoverage,
    /// Supported paths without a stored extraction result.
    pub skipped_files: usize,
    /// Paths with no supported extractor.
    pub unsupported_files: usize,
}

/// Coverage of the pinned generation and manifests from the current workspace.
#[derive(Debug)]
pub struct StatusCoverage {
    /// Extraction coverage in language label order.
    pub languages: Vec<StatusLanguageCoverage>,
    /// Manifest paths in repository-relative order.
    pub manifests: Vec<RelativePath>,
    /// More manifests were found than fit in the report.
    pub manifests_truncated: bool,
}

impl StatusCoverage {
    pub(super) fn new(languages: Vec<StatusLanguageCoverage>, files: &[WalkedFile]) -> Self {
        let ManifestDiscovery { paths, truncated } = discover_manifests(files);
        Self {
            languages,
            manifests: paths,
            manifests_truncated: truncated,
        }
    }
}

pub(super) fn pinned(
    store: &mut Store,
) -> Result<Option<(PublishedSnapshot, Vec<StatusLanguageCoverage>)>, StoreError> {
    let ids = Language::ALL
        .into_iter()
        .zip(crate::current_extractor_ids())
        .collect();
    Ok(store.published_coverage(&ids)?.map(|pinned| {
        let languages = languages(pinned.languages, pinned.unsupported_files, &ids);
        (pinned.snapshot, languages)
    }))
}

fn languages(
    counts: BTreeMap<Language, ExtractionCoverage>,
    unsupported_files: usize,
    ids: &BTreeMap<Language, &'static str>,
) -> Vec<StatusLanguageCoverage> {
    let mut languages: Vec<_> = counts
        .into_iter()
        .map(|(language, counts)| StatusLanguageCoverage {
            language: language.as_str(),
            extractor: ids.get(&language).copied(),
            skipped_files: counts
                .indexed_files
                .saturating_sub(counts.extracted_files)
                .saturating_sub(counts.error_files),
            counts,
            unsupported_files: 0,
        })
        .collect();
    if unsupported_files > 0 {
        languages.push(StatusLanguageCoverage {
            language: "unsupported",
            extractor: None,
            skipped_files: 0,
            counts: ExtractionCoverage {
                indexed_files: unsupported_files,
                ..ExtractionCoverage::default()
            },
            unsupported_files,
        });
    }
    languages.sort_unstable_by_key(|row| row.language);
    languages
}
