//! Typed errors for the live LSP adapter.

use rhumbly_core::CoreError;
use std::io;
use thiserror::Error;

/// Machine-readable explanation for an unavailable live LSP result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LspReason {
    /// The server did not finish initial loading before the deadline.
    Loading,
    /// The rustup proxy could not find the requested component.
    ServerMissingComponent,
    /// The server could not find its .NET runtime.
    ServerMissingRuntime,
    /// The server's index cache could not be written.
    ServerCacheUnwritable,
    /// The server did not load the document's project.
    ProjectNotLoaded,
    /// A workspace-wide empty report has no evidence of project loading.
    ProjectLoadUnconfirmed,
    /// The server could not discover a project.
    NoProject,
    /// The server process exited unexpectedly.
    ServerCrashed,
    /// The server does not implement the requested method.
    UnsupportedMethod,
}

/// Failure returned by the live LSP adapter.
#[derive(Debug, Error)]
pub enum LspLiveError {
    /// Server execution was attempted without explicit trust approval.
    #[error("language server execution requires explicit trust approval")]
    UntrustedServer,
    /// Server command executable failed validation.
    #[error("invalid language server executable: {0}")]
    InvalidExecutable(&'static str),
    /// Server command argument contains an invalid byte sequence.
    #[error("language server argument must not contain NUL bytes")]
    InvalidArg,
    /// Allowlisted environment variable name failed validation.
    #[error("invalid allowlisted environment variable name")]
    InvalidEnv,
    /// Workspace root could not be resolved as a canonical directory.
    #[error("invalid workspace root {0}")]
    InvalidWorkspaceRoot(String),
    /// Workspace-specific settings could not be loaded.
    #[error(transparent)]
    WorkspaceSettings(#[from] rhumbly_workspace::LspSettingsError),
    /// Underlying I/O error communicating with the server or reading workspace files.
    #[error("LSP I/O failed: {0}")]
    Io(#[from] io::Error),
    /// Request or shutdown exceeded the configured wall-clock deadline.
    #[error("language server request timed out")]
    Timeout,
    /// The readiness deadline expired before initial project loading finished.
    #[error("language server is still loading")]
    Loading,
    /// The server reported that it could not discover a project.
    #[error("language server could not discover a project")]
    NoProject,
    /// The rustup proxy could not launch the requested server component.
    #[error("language server rustup component is missing")]
    ServerMissingComponent,
    /// The .NET host reported a missing runtime.
    #[error("the server needs a .NET runtime that was not found; check DOTNET_ROOT")]
    ServerMissingRuntime,
    /// Phpactor could not create its dirty index marker.
    #[error("the language server's cache folder is not writable")]
    ServerCacheUnwritable,
    /// The server returned an empty answer without loading the project.
    #[error(
        "the language server did not load the project, or the file belongs to none, so the result is inconclusive"
    )]
    ProjectNotLoaded,
    /// Loading could not be checked for the empty workspace report.
    #[error("project loading was not confirmed for this empty workspace diagnostics report")]
    ProjectLoadUnconfirmed,
    /// The server has no capability for the requested method.
    #[error("language server method is unsupported")]
    UnsupportedMethod,
    /// The rustup proxy would use an invalid or unsafe toolchain selection.
    #[error("invalid rustup toolchain: {0}")]
    InvalidToolchain(String),
    /// Incoming or outgoing payload exceeded the configured message limit.
    #[error("LSP message size {size} exceeds limit {max}")]
    MessageTooLarge {
        /// Declared or serialized byte length.
        size: usize,
        /// Configured upper bound.
        max: usize,
    },
    /// Header block exceeded the configured byte limit.
    #[error("LSP header block exceeds byte limit")]
    HeaderTooLarge,
    /// Header block exceeded the configured line limit.
    #[error("LSP header block exceeds line limit")]
    TooManyHeaderLines,
    /// Server sent too many notifications before responding to an active request.
    #[error("exceeded maximum of {limit} skipped LSP notifications")]
    TooManyNotifications {
        /// Configured upper bound.
        limit: usize,
    },
    /// Server returned more target locations than the configured cap.
    #[error("LSP response contains {count} targets, exceeding limit {limit}")]
    TooManyTargets {
        /// Number of target locations in the response.
        count: usize,
        /// Configured upper bound.
        limit: usize,
    },
    /// Malformed LSP framing or JSON-RPC payload.
    #[error("LSP protocol error: {0}")]
    Protocol(String),
    /// JSON-RPC error object returned by the language server.
    #[error("LSP server error ({code}): {message}")]
    RpcError {
        /// JSON-RPC numeric error code.
        code: i64,
        /// Server-supplied diagnostic message.
        message: String,
    },
    /// JSON serialization or deserialization failure.
    #[error("LSP JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Returned URI could not be parsed as a valid local `file://` URI.
    #[error("invalid LSP file URI: {0}")]
    InvalidUri(String),
    /// Returned URI escaped the canonical workspace root or traversed a symlink.
    #[error("LSP URI escapes workspace scope: {0}")]
    OutsideWorkspace(String),
    /// Byte offset or UTF-16 position could not be mapped in the target file.
    #[error("LSP position or range out of bounds for file")]
    InvalidPosition,
    /// A requested rename replacement is invalid.
    #[error("new name must contain 1 to 256 bytes and no control characters")]
    InvalidNewName,
    /// Git workspace metadata could not be read for an edit preview.
    #[error(transparent)]
    Workspace(#[from] rhumbly_workspace::WorkspaceError),
    /// Disk contents no longer match the source used for this LSP request.
    #[error("source changed during live LSP navigation")]
    SourceChanged,
    /// Language server process exited unexpectedly before completing the request.
    #[error("language server exited unexpectedly")]
    ServerExited,
    /// Core data contract rejected a derived value.
    #[error("invalid Rhumbly core value")]
    Core(#[from] CoreError),
}

impl LspLiveError {
    /// Stable reason for a recognized unavailable-result condition.
    pub fn reason(&self) -> Option<LspReason> {
        Some(match self {
            Self::Loading => LspReason::Loading,
            Self::NoProject => LspReason::NoProject,
            Self::ServerMissingComponent => LspReason::ServerMissingComponent,
            Self::ServerMissingRuntime => LspReason::ServerMissingRuntime,
            Self::ServerCacheUnwritable => LspReason::ServerCacheUnwritable,
            Self::ProjectNotLoaded => LspReason::ProjectNotLoaded,
            Self::ProjectLoadUnconfirmed => LspReason::ProjectLoadUnconfirmed,
            Self::ServerExited => LspReason::ServerCrashed,
            Self::UnsupportedMethod | Self::RpcError { code: -32601, .. } => {
                LspReason::UnsupportedMethod
            }
            _ => return None,
        })
    }
}
