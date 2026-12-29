use crate::wire::ErrorPayload;
use rhumbly_adapters::lsp_live::LspLiveError;
use rhumbly_context::ContextError;
use rhumbly_core::CoreError;
use rhumbly_index::IndexError;
use rhumbly_search::SearchError;
use rhumbly_workspace::WorkspaceError;
use std::{io, path::PathBuf};
use thiserror::Error;

/// Errors returned by daemon configuration, IPC, authentication, framing, or execution.
#[derive(Debug, Error)]
pub enum DaemonError {
    /// Configuration failed validation.
    #[error("invalid daemon configuration: {0}")]
    Config(String),
    /// Workspace discovery or validation failed.
    #[error("workspace error: {0}")]
    Workspace(#[from] WorkspaceError),
    /// Core value validation failed.
    #[error("core validation error: {0}")]
    Core(#[from] CoreError),
    /// Index operation failed.
    #[error("index error: {0}")]
    Index(#[from] IndexError),
    /// Search operation failed.
    #[error("search error: {0}")]
    Search(#[from] SearchError),
    /// Context compilation failed.
    #[error("context error: {0}")]
    Context(#[from] ContextError),
    /// Live language server operation failed.
    #[error("LSP error: {0}")]
    Lsp(#[from] LspLiveError),
    /// Caller lacks permission for the requested daemon operation.
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    /// Request parameters failed validation.
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// Filesystem access failed at a specific path.
    #[error("I/O error at {:?}: {source}", rhumbly_core::simplified(path))]
    Io {
        /// Path involved in the failure.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// Stream or listener transport failure.
    #[error("IPC transport error: {0}")]
    Ipc(#[source] io::Error),
    /// Refused an unsafe filesystem path, symlink, or permission mode.
    #[error("unsafe path {:?}: {reason}", rhumbly_core::simplified(path))]
    UnsafePath {
        /// Rejected path.
        path: PathBuf,
        /// Reason the path was rejected.
        reason: &'static str,
    },
    /// Wire framing or JSON envelope violation.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// Duplicate concurrent request identifier.
    #[error("request id {0:?} is already active")]
    DuplicateRequestId(String),
    /// Request exceeded the framed payload limit.
    #[error("frame exceeds maximum size of {0} bytes")]
    FrameTooLarge(usize),
    /// Server returned a structured error response.
    #[error("daemon returned {}: {}", .0.code.as_str(), .0.message)]
    Remote(ErrorPayload),
    /// Background accept loop panicked or terminated unexpectedly.
    #[error("daemon server thread failed")]
    ServerThread,
}

impl DaemonError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub(crate) fn unsafe_path(path: impl Into<PathBuf>, reason: &'static str) -> Self {
        Self::UnsafePath {
            path: path.into(),
            reason,
        }
    }
}
