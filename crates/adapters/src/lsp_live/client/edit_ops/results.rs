use crate::lsp_live::LspEditPreview;
use rhumbly_core::RelativePath;
use serde::Serialize;

/// Outcome of a rename preview request.
#[derive(Default, Debug, Serialize)]
pub struct LspRenamePreview {
    /// The server does not advertise rename.
    pub unsupported: bool,
    /// The server returned null for preparation or rename, or a rename without changes.
    pub rejected: bool,
    /// File of an installed dependency that the rename would change. The rename is rejected then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependency_file: Option<RelativePath>,
    /// Whether the server finished loading the file's project before it answered.
    /// Absent for servers whose loading Rhumbly does not check per project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_loaded: Option<bool>,
    /// Grounded proposed changes, when supplied by the server.
    pub preview: Option<LspEditPreview>,
}

/// A code action and its optional edit preview.
#[derive(Debug, Serialize)]
pub struct LspCodeActionPreview {
    /// Human-readable action title.
    pub title: String,
    /// Server action kind.
    pub kind: Option<String>,
    /// Whether the server marks this action as preferred.
    pub is_preferred: Option<bool>,
    /// Server-provided reason the action is disabled.
    pub disabled_reason: Option<String>,
    /// Command ID supplied by the server. Its arguments are discarded.
    pub command_not_executed: Option<String>,
    /// Origin of an Rhumbly-synthesized proposal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
    /// Diagnostic code, or DiagnosticTag 1 when the server supplied no code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synthesized_from_diagnostic: Option<serde_json::Value>,
    /// Grounded proposed changes.
    pub preview: Option<LspEditPreview>,
}

/// Outcome of a code action preview request.
#[derive(Default, Debug, Serialize)]
pub struct LspCodeActionsPreview {
    /// The server does not advertise code actions.
    pub unsupported: bool,
    /// The action list or a nested workspace edit exceeded a bound.
    pub truncated: bool,
    /// Proposed actions in server order.
    pub actions: Vec<LspCodeActionPreview>,
}

/// Outcome of a document formatting preview.
#[derive(Default, Debug, Serialize)]
pub struct LspFormatPreview {
    /// The server does not advertise document formatting.
    pub unsupported: bool,
    /// Grounded proposed replacements, when supplied by the server.
    pub preview: Option<LspEditPreview>,
}
