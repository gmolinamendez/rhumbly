use super::{Output, escaped, short_revision};
use rhumbly_core::{ExtractionCounts, Revision};
use rhumbly_index::{GenerationId, IndexReport, ScipImportReport, SkipCounts, semantic};
use serde::Serialize;
use std::io::Write;

impl<W: Write> Output<W> {
    pub(crate) fn index(
        &mut self,
        report: &IndexReport,
        scip: Option<&ScipImportReport>,
        semantic: Option<&semantic::Report>,
    ) -> anyhow::Result<()> {
        let fields = IndexFields {
            generation: report.generation,
            revision: report.revision.as_ref(),
            files_indexed: report.files_indexed,
            oversized: report.oversized,
            skipped: (&report.skipped).into(),
            unreadable: report.unreadable,
            changed_during_index: report.changed_during_index,
            extraction: &report.extraction,
            elapsed_ms: report.elapsed_ms,
            scip,
            semantic,
        };
        let mut compact = compact(report, scip);
        let schema = if let Some(semantic) = semantic {
            append_semantic(&mut compact, semantic);
            "rhumbly.index.v2"
        } else {
            "rhumbly.index.v1"
        };
        self.emit(schema, fields, format_args!("{compact}"))
    }
}

fn compact(report: &IndexReport, scip: Option<&ScipImportReport>) -> String {
    // Keep the count labels in sync with the JSON extraction fields.
    let mut line = format!(
        "index: generation {}  rev {}  {} files  {} oversized  {} skipped  {} ignore errors  {} unreadable  {} changed during index  {} too deep  {} extracted  {} cached  {} partial  {} failed  {} timed out  {} extraction skipped  {} extraction skipped large  {} skipped symbols  {} new_symbols  {} skipped references  {} dynamic_calls  {} unsupported_calls  {} new_references  {} ms",
        report.generation,
        short_revision(report.revision.as_ref()),
        report.files_indexed,
        report.oversized,
        report.skipped.symlinks
            + report.skipped.invalid_paths
            + report.skipped.secrets
            + report.skipped.unreadable,
        report.skipped.ignore_errors,
        report.unreadable + report.skipped.unreadable,
        report.changed_during_index,
        report.skipped.too_deep,
        report.extraction.extracted,
        report.extraction.extraction_cached,
        report.extraction.extraction_partial,
        report.extraction.extraction_failed,
        report.extraction.extraction_timeout,
        report.extraction.extraction_skipped,
        report.extraction.extraction_skipped_large,
        report.extraction.extraction_skipped_symbols,
        report.extraction.new_symbols,
        report.extraction.extraction_skipped_references,
        report.extraction.dynamic_calls,
        report.extraction.unsupported_calls,
        report.extraction.new_references,
        report.elapsed_ms,
    );
    if let Some(scip) = scip {
        use std::fmt::Write as _;
        let _ = write!(
            line,
            "  scip {}  {} docs  {} semantic_symbols  {} semantic_edges  {} skipped_docs  {} skipped_occurrences",
            escaped(&scip.extractor),
            scip.documents_processed,
            scip.symbols_imported,
            scip.edges_imported,
            scip.skipped_documents,
            scip.skipped_occurrences,
        );
    }
    line
}

fn append_semantic(line: &mut String, semantic: &semantic::Report) {
    use std::fmt::Write as _;
    if semantic.partial {
        line.push_str("\nsemantic coverage: partial");
    }
    for report in &semantic.languages {
        let _ = write!(
            line,
            "\nsemantic {}: {} {}  {} ms  {} docs  {} occurrences",
            report.language,
            report.tool,
            report.status.as_str(),
            report.duration_ms,
            report.documents_ingested,
            report.occurrences_ingested
        );
        if let Some(path) = &report.executable {
            let _ = write!(line, "  executable {}", escaped(&path.to_string_lossy()));
        }
        if let Some(path) = &report.setup_executable {
            let _ = write!(line, "  composer {}", escaped(&path.to_string_lossy()));
        }
        if let Some(version) = &report.version {
            let _ = write!(line, "  version {}", escaped(version));
        }
        if let Some(detail) = &report.detail {
            let _ = write!(line, "  {}", escaped(detail));
        }
        if !report.stderr_tail.is_empty() && report.status != semantic::Status::Ok {
            let _ = write!(line, "  stderr: {}", escaped(&report.stderr_tail));
        }
    }
}

#[derive(Serialize)]
struct IndexFields<'a> {
    generation: GenerationId,
    revision: Option<&'a Revision>,
    files_indexed: usize,
    oversized: usize,
    skipped: SkipFields,
    unreadable: usize,
    changed_during_index: usize,
    #[serde(flatten)]
    extraction: &'a ExtractionCounts,
    elapsed_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    scip: Option<&'a ScipImportReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    semantic: Option<&'a semantic::Report>,
}

#[derive(Serialize)]
struct SkipFields {
    symlinks: usize,
    invalid_paths: usize,
    secrets: usize,
    ignore_errors: usize,
    unreadable: usize,
    too_deep: usize,
}

impl From<&SkipCounts> for SkipFields {
    fn from(counts: &SkipCounts) -> Self {
        Self {
            symlinks: counts.symlinks,
            invalid_paths: counts.invalid_paths,
            secrets: counts.secrets,
            ignore_errors: counts.ignore_errors,
            unreadable: counts.unreadable,
            too_deep: counts.too_deep,
        }
    }
}
