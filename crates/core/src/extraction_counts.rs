use serde::Serialize;

/// Structural extraction activity for one index generation.
#[derive(Debug, Default, Serialize)]
pub struct ExtractionCounts {
    /// Distinct content and extractor pairs newly extracted, including partial output.
    pub extracted: usize,
    /// Published paths reusing an extraction from a prior generation.
    pub extraction_cached: usize,
    /// New partial content and extractor pairs, included in extracted.
    pub extraction_partial: usize,
    /// New deterministic failures, counted by content and extractor pair.
    pub extraction_failed: usize,
    /// Timed-out content and extractor pairs. These are retried on the next run.
    pub extraction_timeout: usize,
    /// Uncached paths skipped after reaching the generation budget or deadline.
    pub extraction_skipped: usize,
    /// Supported paths exceeding the per-file parser input bound.
    pub extraction_skipped_large: usize,
    /// Individual definitions skipped within newly extracted content.
    pub extraction_skipped_symbols: usize,
    /// Definitions written for distinct content and extractor pairs.
    pub new_symbols: usize,
    /// Individual references skipped within newly extracted content.
    pub extraction_skipped_references: usize,
    /// PHP dynamic call sites excluded within newly extracted content.
    pub dynamic_calls: usize,
    /// Calls without a spelled callee name within newly extracted content.
    pub unsupported_calls: usize,
    /// References written for distinct content and extractor pairs.
    pub new_references: usize,
}
