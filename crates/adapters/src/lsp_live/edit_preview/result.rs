use crate::ExtractorId;
use crate::lsp_live::documents::serialize_range;
use rhumbly_core::{ByteRange, Certainty, RelativePath};
use serde::Serialize;

/// A proposed replacement grounded against source bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspPreviewEdit {
    /// In-workspace path, when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<RelativePath>,
    /// Canonical external file path, when opted in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_path: Option<String>,
    /// Whether grounding read the target outside the workspace.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    /// Canonical UTF-8 byte range to replace.
    #[serde(serialize_with = "serialize_range")]
    pub byte_range: ByteRange,
    /// One-based start line in the grounded source for a rename edit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    /// Display excerpt carried with the first rename edit on a source line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resulting_line: Option<String>,
    /// BLAKE3 digest of the source bytes.
    pub file_hash: String,
    /// Workspace revision associated with the request.
    pub revision: String,
    /// Replacement text as proposed by the server.
    pub new_text: String,
    /// Live LSP extractor identity.
    pub extractor: ExtractorId,
    /// Grounding certainty.
    pub certainty: Certainty,
}

/// Resource operation kinds reported without interpreting their paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LspUnsupportedOperation {
    /// Create a file.
    Create,
    /// Rename or move a file.
    Rename,
    /// Delete a file.
    Delete,
}

/// Bounded read-only view of a WorkspaceEdit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspEditPreview {
    /// Grounded text replacements.
    pub edits: Vec<LspPreviewEdit>,
    /// Resource operations omitted from text grounding.
    pub unsupported_operations: Vec<LspUnsupportedOperation>,
    /// Number of inspected targets rejected during validation.
    pub rejected_targets: usize,
    /// Certainty of the grounded edits.
    pub certainty: Certainty,
    /// Whether a bound omitted any part of the proposal.
    pub truncated: bool,
}

impl LspEditPreview {
    /// Whether the server proposed nothing at all, as opposed to changes Rhumbly could not ground.
    pub(in crate::lsp_live) fn is_empty(&self) -> bool {
        self.edits.is_empty()
            && self.unsupported_operations.is_empty()
            && self.rejected_targets == 0
            && !self.truncated
    }
}
