//! Context compilation (FR-07) and expansion over the published index.
//!
//! `rhumbly context` ranks and packs source-grounded units for a task under a hard byte
//! budget; `rhumbly expand` re-verifies and returns the bytes behind an item's handle.
//! This crate coordinates the existing engine: symbol lookup, literal and path search, and
//! call links come from `rhumbly-search`. It adds term extraction, reciprocal rank fusion,
//! overlap merging, budget packing and expansion handles. Relationship evidence is `candidate`
//! (name matches); source bytes are `explicit`. Nothing here is `verified_static`.
//!
//! Version 0, unevaluated: the pipeline constants are starting points, not measured results.
#![forbid(unsafe_code)]

mod base64;
mod channels;
mod compile;
mod error;
mod expand;
mod fusion;
mod handle;
mod pack;
mod report;
mod run;
mod seed;
mod terms;
mod tokenizer;
mod units;
mod views;

use rhumbly_core::Language;
use run::Run;
use seed::{Anchor, Seed};
use std::time::Duration;

pub use compile::compile;
pub use error::ContextError;
pub use expand::{ExpandRequest, expand};
pub use handle::{Handle, MAX_HANDLE_BYTES};
pub use pack::{OMISSION_LIMIT, item_cost};
pub use report::{
    ChannelStats, ContextCoverage, ContextItem, ContextReport, ContextTruncation, ExpandReport,
    ItemProvenance, ItemSymbol, Omission, OmissionReason, UnitKind, View,
};
pub use seed::{Channel, Evidence};
pub use terms::{MAX_TASK_BYTES, MAX_TERMS, Term, TermKind, extract_terms, sub_words};

pub use tokenizer::{Tokenizer, count_code_tokens};

/// Default item byte budget.
pub const DEFAULT_BUDGET_BYTES: usize = 20_000;
/// Largest accepted item byte budget.
pub const MAX_BUDGET_BYTES: usize = 1_048_576;
/// Default item limit.
pub const DEFAULT_LIMIT: usize = 40;
/// Largest accepted item limit.
pub const MAX_LIMIT: usize = 500;
/// Default expansion byte budget.
pub const DEFAULT_EXPAND_BUDGET_BYTES: usize = 8_000;
/// Token estimate method name: the byte count divided by three, rounded up. Not exact.
pub const TOKEN_ESTIMATE_METHOD: &str = "bytes_div_3_ceil";

/// A context compilation request.
#[derive(Clone, Debug)]
pub struct ContextRequest {
    /// Task description, at most [`MAX_TASK_BYTES`].
    pub task: String,
    /// Hard byte bound for the `items` array.
    pub budget_bytes: usize,
    /// Most items emitted.
    pub limit: usize,
    /// Restrict symbol, relationship and match candidates to one language.
    pub language: Option<Language>,
    /// Refuse stale files, missing extractions and a generation change instead of reporting
    /// a partial snapshot.
    pub strict: bool,
    /// Wall-clock limit for the whole compilation. At expiry it stops and reports
    /// `query_timeout`.
    pub timeout: Duration,
}

/// Estimated token count for `bytes` of output, never an exact tokenizer count.
pub const fn token_estimate(bytes: usize) -> usize {
    bytes.div_ceil(3)
}
