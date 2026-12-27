//! Source-text accounting shared by every runner.
use serde::Serialize;
use std::{collections::BTreeSet, time::Duration};

/// Identical output and time limits for each tool on a query.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// Hard cap on emitted source bytes.
    pub bytes: usize,
    /// Query time limit, independent of index setup.
    pub timeout: Duration,
}

/// A half-open range of source bytes in a repository-relative file.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Span {
    /// Repository-relative source path.
    pub path: String,
    /// Inclusive byte offset.
    pub start_byte: usize,
    /// Exclusive byte offset.
    pub end_byte: usize,
    /// Dot-qualified enclosing symbol for caller identity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enclosing_symbol: Option<String>,
}

/// Ranked ranges retained by the shared budget enforcer.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Output {
    /// Admitted spans in tool order.
    pub spans: Vec<Span>,
    /// Source bytes charged, including any repeated bytes.
    pub emitted_bytes: usize,
    /// Estimated tokens, rounded up.
    pub token_estimate: usize,
    /// Name of the estimate, not a tokenizer.
    pub token_estimate_method: &'static str,
    /// Reasons the Rhumbly call engine omitted results before shared packing.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub truncation_reasons: BTreeSet<&'static str>,
}

/// Keeps whole spans in tool order, skipping any span that cannot fit.
pub fn pack(candidates: impl IntoIterator<Item = Span>, budget: Budget) -> Output {
    let mut spans = Vec::new();
    let mut emitted_bytes = 0;
    for span in candidates {
        let bytes = span.end_byte.saturating_sub(span.start_byte);
        if bytes > 0 && bytes <= budget.bytes - emitted_bytes {
            emitted_bytes += bytes;
            spans.push(span);
        }
    }
    Output {
        spans,
        emitted_bytes,
        token_estimate: rhumbly_context::token_estimate(emitted_bytes),
        token_estimate_method: rhumbly_context::TOKEN_ESTIMATE_METHOD,
        truncation_reasons: BTreeSet::new(),
    }
}
