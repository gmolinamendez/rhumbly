//! Loopback-only local graph explorer and read-only HTTP API (FR-14, §6).
#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::expect_used))]

pub mod api;
pub mod assets;
pub mod auth;
pub mod http;
pub mod server;
pub mod view;

pub use auth::SessionToken;
pub use server::{LoopbackBind, UiConfig, UiHandle, UiServer};

use std::{io, net::SocketAddr};
use thiserror::Error;

/// Errors returned by the local graph explorer server and views.
#[derive(Debug, Error)]
pub enum UiError {
    /// Refused to bind to a non-loopback IP address.
    #[error("local explorer must bind strictly to 127.0.0.1, got {0}")]
    NonLoopbackAddress(SocketAddr),
    /// Could not obtain high-entropy bytes for session authentication.
    #[error("failed to read session token entropy")]
    EntropyUnavailable(#[source] io::Error),
    /// Invalid configuration parameter.
    #[error("invalid UI server configuration: {0}")]
    InvalidConfig(&'static str),
    /// Underlying network or filesystem I/O error.
    #[error("I/O error in UI server")]
    Io(#[from] io::Error),
    /// Index discovery or status lookup failed.
    #[error("index operation failed")]
    Index(#[from] rhumbly_index::IndexError),
    /// Read-only store query failed.
    #[error("store query failed")]
    Store(#[from] rhumbly_store::StoreError),
    /// Workspace discovery or safe file access failed.
    #[error("workspace operation failed")]
    Workspace(#[from] rhumbly_workspace::WorkspaceError),
    /// Core data contract validation failed.
    #[error("core contract error")]
    Core(#[from] rhumbly_core::CoreError),
    /// JSON serialization failed.
    #[error("JSON serialization failed")]
    Json(#[from] serde_json::Error),
}
