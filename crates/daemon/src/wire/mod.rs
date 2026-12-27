//! Bounded JSONL framing and versioned request/response envelopes.

mod params;
mod payloads;

pub use params::{
    ContextParams, DiagnosticsParams, IndexParams, SearchParams, SemanticParams, SymbolParams,
    WireDiagnosticSeverity, WireHierarchyDirection, WireSearchMode, WireSemanticOperation,
};
pub use payloads::{
    ResponsePayload, WireByteRange, WireContextItem, WireProvenance, WireSearchHit, WireSymbolHit,
};

use crate::DaemonError;
use rhumbly_store::GenerationId;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    time::{Duration, Instant},
};

/// Current wire protocol schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// Outcome of reading one newline-delimited JSONL frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameRead {
    /// Clean end-of-stream before any bytes were read.
    Eof,
    /// Frame exceeded `max_frame_bytes` before allocation.
    TooLarge,
    /// Complete frame stored in the caller buffer (without trailing newline).
    Line,
}

/// Reads one newline-delimited frame into `buf`, enforcing `max_frame_bytes` before growing `buf`.
pub fn read_frame<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_frame_bytes: usize,
) -> io::Result<FrameRead> {
    read_frame_until(reader, buf, max_frame_bytes, None, |_, _| {})
}

/// Reads one newline-delimited frame into `buf`, enforcing `max_frame_bytes` and an optional
/// wall-clock `deadline`.
///
/// Invokes `on_wait` with the remaining duration before each `fill_buf` call when `deadline` is
/// set so socket readers can tighten read timeouts and defeat slow-loris senders.
pub fn read_frame_until<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_frame_bytes: usize,
    deadline: Option<Instant>,
    mut on_wait: impl FnMut(&mut R, Duration),
) -> io::Result<FrameRead> {
    buf.clear();
    loop {
        if let Some(limit) = deadline {
            let now = Instant::now();
            if now >= limit {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "frame read exceeded wall-clock deadline",
                ));
            }
            on_wait(reader, limit.saturating_duration_since(now));
        }
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if available.is_empty() {
            return Ok(if buf.is_empty() {
                FrameRead::Eof
            } else {
                FrameRead::Line
            });
        }
        let newline = available.iter().position(|&byte| byte == b'\n');
        let chunk = &available[..newline.unwrap_or(available.len())];
        let remaining = max_frame_bytes.saturating_sub(buf.len());
        if chunk.len() > remaining {
            buf.clear();
            return Ok(FrameRead::TooLarge);
        }
        buf.extend_from_slice(chunk);
        let consumed = chunk.len() + usize::from(newline.is_some());
        reader.consume(consumed);
        if newline.is_some() {
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(FrameRead::Line);
        }
    }
}

/// Serializes `value` as a single JSONL line if within `max_frame_bytes`, then writes and flushes.
pub fn write_frame<W: Write, T: Serialize>(
    writer: &mut W,
    value: &T,
    max_frame_bytes: usize,
) -> Result<(), DaemonError> {
    let encoded =
        serde_json::to_vec(value).map_err(|err| DaemonError::Protocol(err.to_string()))?;
    if encoded.len() > max_frame_bytes {
        return Err(DaemonError::FrameTooLarge(max_frame_bytes));
    }
    writer.write_all(&encoded).map_err(DaemonError::Ipc)?;
    writer.write_all(b"\n").map_err(DaemonError::Ipc)?;
    writer.flush().map_err(DaemonError::Ipc)?;
    Ok(())
}

/// Versioned request envelope sent from client to daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestEnvelope {
    /// Protocol schema version (must equal [`SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// Caller-supplied request identifier echoed on the response.
    pub request_id: String,
    /// Per-session bearer token verified in constant time.
    #[serde(default)]
    pub auth_token: Option<String>,
    /// Optional workspace path; must resolve inside the pinned `repo_root`.
    #[serde(default)]
    pub repo_path: Option<PathBuf>,
    /// Requested daemon operation.
    pub command: DaemonCommand,
}

/// Parameters for a read-only graph pattern.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryParams {
    pub pattern: String,
    pub revision: Option<String>,
    pub limit: usize,
    pub budget_bytes: usize,
    pub timeout_ms: u64,
    pub strict: bool,
}

/// Operations supported by the warm daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DaemonCommand {
    /// Liveness and identity check.
    Ping,
    /// Check freshness of the latest published generation.
    Status,
    /// Run incremental indexing and publish a generation.
    Index(IndexParams),
    /// Run lexical/path search via `rhumbly-search`.
    Search(SearchParams),
    /// Run definition lookup via `rhumbly-search`.
    Symbol(SymbolParams),
    /// Compile task context via `rhumbly-context`.
    Context(ContextParams),
    /// Render a bounded projection view.
    Graph(crate::GraphParams),
    /// Execute a bounded read-only graph pattern.
    Query(QueryParams),
    /// Run a live semantic LSP query via the warm LSP pool.
    Semantic(SemanticParams),
    /// Run a live LSP diagnostics query via the warm LSP pool.
    Diagnostics(DiagnosticsParams),
    /// Request cooperative cancellation of an active request.
    Cancel {
        /// Identifier of the in-flight request to cancel.
        request_id: String,
    },
    /// Gracefully stop the daemon and remove its socket.
    Shutdown,
}

/// Machine-readable daemon error classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Missing or invalid session token.
    Unauthorized,
    /// Malformed request, unknown field, invalid bounds, or path escape.
    InvalidRequest,
    /// Strict freshness or missing-index check failed.
    StaleSnapshot,
    /// Request exceeded its wall-clock deadline.
    Timeout,
    /// Request was cancelled via `Cancel`.
    Cancelled,
    /// Concurrency limit reached; no slot available.
    Busy,
    /// Unexpected internal error.
    Internal,
}

impl ErrorCode {
    /// Stable wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::InvalidRequest => "invalid_request",
            Self::StaleSnapshot => "stale_snapshot",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::Busy => "busy",
            Self::Internal => "internal",
        }
    }
}

/// Structured error body returned inside [`ResponseEnvelope`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorPayload {
    /// Typed error category.
    pub code: ErrorCode,
    /// Human-readable error message.
    pub message: String,
}

/// Snapshot freshness metadata attached to query responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotMeta {
    /// Pinned SQLite generation identifier, if published.
    pub generation: Option<GenerationId>,
    /// Git revision of the snapshot, if available.
    pub revision: Option<String>,
    /// Wire freshness state (`fresh | partial | stale | unavailable`).
    pub freshness: String,
}

/// Versioned response envelope returned by the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponseEnvelope {
    /// Protocol schema version ([`SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// Echoed request identifier.
    pub request_id: String,
    /// Whether the request succeeded.
    pub ok: bool,
    /// Snapshot freshness metadata when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<SnapshotMeta>,
    /// Successful response payload.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<ResponsePayload>,
    /// Structured error payload when `ok` is `false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorPayload>,
}

impl ResponseEnvelope {
    /// Builds a successful response envelope.
    pub fn success(
        request_id: impl Into<String>,
        snapshot: Option<SnapshotMeta>,
        payload: ResponsePayload,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            request_id: request_id.into(),
            ok: true,
            snapshot,
            payload: Some(payload),
            error: None,
        }
    }

    /// Builds an error response envelope.
    pub fn error(
        request_id: impl Into<String>,
        code: ErrorCode,
        message: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            request_id: request_id.into(),
            ok: false,
            snapshot: None,
            payload: None,
            error: Some(ErrorPayload {
                code,
                message: message.into(),
            }),
        }
    }

    /// Converts the envelope into its typed payload or [`DaemonError::Remote`].
    pub fn into_result(self) -> Result<ResponsePayload, DaemonError> {
        if self.ok {
            self.payload.ok_or_else(|| {
                DaemonError::Protocol("ok response missing payload field".to_owned())
            })
        } else {
            let err = self.error.unwrap_or_else(|| ErrorPayload {
                code: ErrorCode::Internal,
                message: "error response missing error payload".to_owned(),
            });
            Err(DaemonError::Remote(err))
        }
    }
}
