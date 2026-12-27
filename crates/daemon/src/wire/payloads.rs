use rhumbly_core::ByteRange;
use serde::{Deserialize, Serialize};

/// Canonical byte offset range `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireByteRange {
    /// Inclusive start byte offset.
    pub start: u64,
    /// Exclusive end byte offset.
    pub end: u64,
}

impl From<ByteRange> for WireByteRange {
    fn from(range: ByteRange) -> Self {
        Self {
            start: range.start(),
            end: range.end(),
        }
    }
}

/// FR-11 provenance metadata on returned facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireProvenance {
    /// Git revision of the pinned generation, if any.
    pub revision: Option<String>,
    /// Hex-encoded BLAKE3 digest of the grounded file, if hashed.
    pub file_hash: Option<String>,
    /// Versioned extractor identifier.
    pub extractor: String,
    /// Certainty class (`verified_static | explicit | inferred | candidate | unresolved`).
    pub certainty: String,
}

/// Grounded search hit returned by `Search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireSearchHit {
    /// `path` or `content`.
    pub kind: String,
    /// Repository-relative path.
    pub path: String,
    /// One-based line number for content hits.
    pub line: Option<u64>,
    /// One-based column byte offset for content hits.
    pub column: Option<u64>,
    /// Canonical byte range of the match.
    pub byte_range: Option<WireByteRange>,
    /// Matched line text, if content hit.
    pub snippet: Option<String>,
    /// Whether the snippet was truncated.
    pub snippet_truncated: Option<bool>,
    /// Source grounding provenance.
    pub provenance: WireProvenance,
}

/// Grounded symbol definition hit returned by `Symbol`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireSymbolHit {
    /// Repository-relative path.
    pub path: String,
    /// Definition kind.
    pub kind: String,
    /// Unqualified symbol name.
    pub name: String,
    /// Dot-qualified symbol name.
    pub qualified_name: String,
    /// Source language.
    pub language: String,
    /// One-based line of the symbol name.
    pub line: u64,
    /// One-based column of the symbol name.
    pub column: u64,
    /// Whole definition byte range.
    pub byte_range: WireByteRange,
    /// Name identifier byte range.
    pub name_range: WireByteRange,
    /// Signature line.
    pub signature: String,
    /// Source grounding provenance.
    pub provenance: WireProvenance,
}

/// Grounded context unit returned by `Context`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireContextItem {
    /// One-based rank.
    pub rank: usize,
    /// Repository-relative path.
    pub path: String,
    /// Byte range shown in `text`.
    pub byte_range: WireByteRange,
    /// One-based starting line.
    pub line: u64,
    /// View kind (`full | signature | window | file_head`).
    pub view: String,
    /// Unit kind (`definition | window | file`).
    pub unit_kind: String,
    /// Qualified symbol name if applicable.
    pub symbol_qualified_name: Option<String>,
    /// Hash-verified source snippet.
    pub text: String,
    /// Fusion score.
    pub score: f64,
    /// Expansion handle if within limit.
    pub handle: Option<String>,
    /// Source grounding provenance.
    pub provenance: WireProvenance,
}

/// Typed payload inside [`crate::ResponseEnvelope`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponsePayload {
    /// Bounded graph view fields.
    Graph { fields: serde_json::Value },
    /// Query fields and their compact rendering.
    Query {
        fields: serde_json::Value,
        compact: String,
    },
    /// Response to `Ping`.
    Pong {
        /// Daemon process identifier.
        pid: u32,
        /// Milliseconds since daemon start.
        uptime_ms: u64,
        /// Canonical repository root pinned by this daemon.
        repo_root: String,
    },
    /// Response to `Status`.
    Status {
        /// Whether the Git revision changed since the published generation.
        revision_changed: bool,
        /// Count of added files.
        added: usize,
        /// Count of modified files.
        modified: usize,
        /// Count of unstable files.
        unstable: usize,
        /// Count of deleted files.
        deleted: usize,
        /// Sample of added paths.
        added_paths: Vec<String>,
        /// Sample of modified paths.
        modified_paths: Vec<String>,
        /// Sample of deleted paths.
        deleted_paths: Vec<String>,
        /// Directories stopped at the depth limit.
        too_deep: usize,
        /// Reason if unavailable.
        reason: Option<String>,
        /// Remedy hint if unavailable.
        remedy: Option<String>,
    },
    /// Response to `Index`.
    Index {
        /// Total files recorded in the generation.
        files_indexed: usize,
        /// Files skipped for hashing due to size limits.
        oversized: usize,
        /// Files unreadable during indexing.
        unreadable: usize,
        /// Files modified mid-index.
        changed_during_index: usize,
        /// Wall time in milliseconds.
        elapsed_ms: u64,
        /// SQLite maintenance warnings.
        maintenance_warnings: Vec<String>,
    },
    /// Response to `Search`.
    Search {
        /// Matched results in deterministic order.
        hits: Vec<WireSearchHit>,
        /// Hashed files read and verified.
        examined_files: usize,
        /// Hashed files left unexamined.
        unexamined_files: usize,
        /// Whether results were truncated.
        truncated: bool,
        /// Reason for truncation, if any.
        truncation_reason: Option<String>,
        /// Count of omitted results.
        omitted_results: usize,
        /// Bytes charged to results.
        budget_used: usize,
        /// Cost of the first rejected result if none fit.
        first_result_cost: Option<usize>,
        /// Count of stale files encountered.
        stale_files: usize,
    },
    /// Response to `Symbol`.
    Symbol {
        /// Matched symbol definitions.
        results: Vec<WireSymbolHit>,
        /// Whether results were truncated.
        truncated: bool,
        /// Reason for truncation, if any.
        truncation_reason: Option<String>,
        /// Count of omitted results.
        omitted_results: usize,
        /// Whether the database candidate cap was hit.
        candidate_cap_hit: bool,
        /// Candidates left unexamined.
        unexamined_candidates: usize,
        /// In-scope files missing extractions.
        missing_extractions: usize,
        /// In-scope files with partial extractions.
        partial_extractions: usize,
        /// Bytes charged to results.
        budget_used: usize,
        /// Cost of the first rejected result if none fit.
        first_result_cost: Option<usize>,
        /// Count of stale files encountered.
        stale_files: usize,
    },
    /// Response to `Context`.
    Context {
        /// Packed context items.
        items: Vec<WireContextItem>,
        /// Count of omitted units.
        omitted_units: usize,
        /// Whether compilation was truncated.
        truncated: bool,
        /// Bytes charged to items.
        budget_used: usize,
        /// Conservative estimated tokens (`bytes_div_3_ceil`).
        estimated_tokens: usize,
        /// Estimator identifier.
        token_estimate_method: String,
    },
    /// Response to `Semantic`.
    Semantic {
        /// Serialized semantic query result.
        result: serde_json::Value,
    },
    /// Response to `Diagnostics`.
    Diagnostics {
        /// Serialized diagnostics query result.
        result: serde_json::Value,
    },
    /// Response to `Cancel`.
    CancelledAck {
        /// Target request identifier.
        target_request_id: String,
        /// Whether the target request was active when cancelled.
        was_active: bool,
    },
    /// Response to `Shutdown`.
    ShutdownAck {
        /// Always `true`.
        shutting_down: bool,
    },
}
