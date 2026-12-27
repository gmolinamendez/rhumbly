//! Bounded, trust-gated live Language Server Protocol (LSP) adapter (FR-03, FR-11).
//!
//! All process launches require [`ServerTrust::ExplicitlyApproved`], run without a shell,
//! clear environment variables outside the explicit allowlist, bound JSON-RPC framing
//! memory and wall-clock time, convert UTF-16 protocol coordinates to canonical UTF-8
//! [`rhumbly_core::ByteRange`]s at the adapter boundary, and enforce strict repository
//! containment (no `..`, no symlinks) on every returned `file://` URI.

pub mod client;
mod diagnostics;
mod documents;
mod edit_preview;
pub mod encoding;
mod error;
mod external;
mod hierarchy;
mod inspection;
mod laravel_auth;
mod preset;
mod resolve;
pub mod transport;
pub mod trust;
pub mod uri;
mod workspace_ops;

pub use client::{
    LIVE_LSP_EXTRACTOR, LiveLspClient, LspClientConfig, LspLocation, LspNavigationResult,
};
pub use client::{
    LspCodeActionPreview, LspCodeActionsPreview, LspFormatPreview, LspRenamePreview,
    validate_new_name,
};
pub use edit_preview::{LspEditPreview, LspPreviewEdit, LspUnsupportedOperation};
pub use encoding::{
    LspPosition, LspRange, byte_offset_to_utf16_position, lsp_range_to_byte_range,
    utf16_position_to_byte_offset,
};
pub use error::{LspLiveError, LspReason};
pub use transport::LspLimits;
pub use trust::ServerTrust;
pub use uri::uri_to_relative_path;

pub use diagnostics::{
    LspDiagnostic, LspDiagnosticOrigin, LspDiagnosticSeverity, LspDiagnosticsResult,
};
pub use hierarchy::{
    HierarchyDirection, LspCallHierarchyCall, LspCallHierarchyResult, LspHierarchyItem,
    LspTypeHierarchyResult,
};
pub use inspection::{LspDocumentSymbol, LspDocumentSymbolResult, LspHover, LspHoverResult};
pub use preset::LspServerPreset;
pub use uri::read_workspace_file;
pub use workspace_ops::{LspWorkspaceSymbol, LspWorkspaceSymbolResult};
