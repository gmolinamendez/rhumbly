use rhumbly_adapters::lsp_live::{HierarchyDirection, LspDiagnosticSeverity};
use rhumbly_search::SearchMode;
use serde::{Deserialize, Serialize};

/// Parameters for `DaemonCommand::Index`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexParams {
    /// Optional cap on files walked.
    #[serde(default)]
    pub max_files: Option<usize>,
    /// Optional cap on single-file bytes hashed.
    #[serde(default)]
    pub max_file_bytes: Option<u64>,
    /// Optional cap on total bytes hashed.
    #[serde(default)]
    pub max_total_bytes: Option<u64>,
}

/// Wire search mode matching `rhumbly_search::SearchMode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireSearchMode {
    /// Path substring hits first, then literal content hits.
    #[default]
    Auto,
    /// Escaped literal content search.
    Literal,
    /// Rust regex content search.
    Regex,
    /// Substring match on workspace-relative paths.
    Path,
}

impl From<WireSearchMode> for SearchMode {
    fn from(mode: WireSearchMode) -> Self {
        match mode {
            WireSearchMode::Auto => Self::Auto,
            WireSearchMode::Literal => Self::Literal,
            WireSearchMode::Regex => Self::Regex,
            WireSearchMode::Path => Self::Path,
        }
    }
}

/// Parameters for `DaemonCommand::Search`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchParams {
    /// Text, regex, or path fragment to search.
    pub pattern: String,
    /// Search mode.
    #[serde(default)]
    pub mode: WireSearchMode,
    /// Match case-insensitively.
    #[serde(default)]
    pub ignore_case: bool,
    /// Maximum number of results.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Hard byte budget for results.
    #[serde(default)]
    pub budget_bytes: Option<usize>,
    /// Refuse stale snapshots instead of returning partial results.
    #[serde(default)]
    pub strict: bool,
    /// Optional per-request timeout in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// Parameters for `DaemonCommand::Symbol`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolParams {
    /// Exact or qualified symbol name.
    pub query: String,
    /// Allowed symbol kind labels (empty means all).
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Optional structural language filter (for example, `typescript`).
    #[serde(default)]
    pub language: Option<String>,
    /// Match ASCII case-insensitively.
    #[serde(default)]
    pub ignore_case: bool,
    /// Maximum number of definitions returned.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Hard byte budget for results.
    #[serde(default)]
    pub budget_bytes: Option<usize>,
    /// Refuse missing extraction coverage or stale files.
    #[serde(default)]
    pub strict: bool,
    /// Optional per-request timeout in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// Parameters for `DaemonCommand::Context`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextParams {
    /// Task description for context compilation.
    pub task: String,
    /// Optional structural language filter (for example, `typescript`).
    #[serde(default)]
    pub language: Option<String>,
    /// Maximum number of emitted items.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Hard byte budget for emitted items.
    #[serde(default)]
    pub budget_bytes: Option<usize>,
    /// Refuse stale files, missing extractions, or generation drift.
    #[serde(default)]
    pub strict: bool,
    /// Optional per-request timeout in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// Live LSP operation supported by `DaemonCommand::Semantic`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireSemanticOperation {
    /// Go to definition.
    Definition,
    /// Find references.
    References,
    /// Find implementations.
    Implementation,
    /// Go to type definition.
    #[serde(alias = "type-definition")]
    TypeDefinition,
    /// Hover documentation and type info.
    Hover,
    /// Document symbols.
    #[serde(alias = "document_symbols")]
    Symbols,
    /// Call hierarchy (incoming / outgoing / both).
    #[serde(alias = "call-hierarchy")]
    CallHierarchy,
    /// Type hierarchy (supertypes / subtypes / both).
    #[serde(alias = "type-hierarchy")]
    TypeHierarchy,
    /// Workspace symbols search.
    #[serde(alias = "workspace-symbols")]
    WorkspaceSymbols,
    /// Preview a rename.
    Rename,
    /// Preview code actions.
    #[serde(alias = "code-actions")]
    CodeActions,
    /// Preview quick-fix actions.
    #[serde(alias = "quick-fix")]
    QuickFix,
    /// Preview import organization.
    #[serde(alias = "organize-imports")]
    OrganizeImports,
    /// Preview document formatting.
    Format,
}

/// Direction for `CallHierarchy` and `TypeHierarchy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireHierarchyDirection {
    /// Incoming callers (`callHierarchy/incomingCalls`).
    Incoming,
    /// Outgoing callees (`callHierarchy/outgoingCalls`).
    Outgoing,
    /// Supertypes (`typeHierarchy/supertypes`).
    Supertypes,
    /// Subtypes (`typeHierarchy/subtypes`).
    Subtypes,
    /// Both directions for the selected hierarchy operation.
    Both,
}

impl From<WireHierarchyDirection> for HierarchyDirection {
    fn from(value: WireHierarchyDirection) -> Self {
        match value {
            WireHierarchyDirection::Incoming => Self::Incoming,
            WireHierarchyDirection::Outgoing => Self::Outgoing,
            WireHierarchyDirection::Supertypes => Self::Supertypes,
            WireHierarchyDirection::Subtypes => Self::Subtypes,
            WireHierarchyDirection::Both => Self::Both,
        }
    }
}

/// Diagnostic severity filter matching `LspDiagnosticSeverity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireDiagnosticSeverity {
    /// Error severity.
    Error,
    /// Warning severity.
    Warning,
    /// Information severity.
    Info,
    /// Hint severity.
    Hint,
}

impl From<WireDiagnosticSeverity> for LspDiagnosticSeverity {
    fn from(value: WireDiagnosticSeverity) -> Self {
        match value {
            WireDiagnosticSeverity::Error => Self::Error,
            WireDiagnosticSeverity::Warning => Self::Warning,
            WireDiagnosticSeverity::Info => Self::Info,
            WireDiagnosticSeverity::Hint => Self::Hint,
        }
    }
}

/// Parameters for `DaemonCommand::Semantic`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticParams {
    /// Repository-relative file path (required except for `WorkspaceSymbols` when `language` is given).
    #[serde(default)]
    pub path: Option<String>,
    /// Optional language preset selector for `WorkspaceSymbols` when `path` is omitted.
    #[serde(default)]
    pub language: Option<String>,
    /// Semantic operation to execute.
    pub operation: WireSemanticOperation,
    /// Canonical zero-based UTF-8 byte offset (required except for `Symbols` and `WorkspaceSymbols`).
    #[serde(default)]
    pub byte_offset: Option<usize>,
    /// Exclusive end offset for a code action range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_byte_offset: Option<usize>,
    /// Proposed rename replacement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    /// Include declaration in `References` results.
    #[serde(default)]
    pub include_declaration: bool,
    /// Hierarchy traversal direction for `CallHierarchy` or `TypeHierarchy`.
    #[serde(default)]
    pub direction: Option<WireHierarchyDirection>,
    /// Symbol query string for `WorkspaceSymbols`.
    #[serde(default)]
    pub query: Option<String>,
    /// Allow opt-in read-only grounding of regular files outside the workspace.
    #[serde(default)]
    pub allow_external_targets: bool,
    /// Optional language server executable override.
    #[serde(default)]
    pub server: Option<String>,
    /// Optional language server argument overrides.
    #[serde(default)]
    pub server_args: Vec<String>,
    /// Maximum returned results (capped at 1024).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Optional per-request timeout in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// Parameters for `DaemonCommand::Diagnostics`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticsParams {
    /// Repository-relative file path (required unless `workspace` is true and `language` is given).
    #[serde(default)]
    pub path: Option<String>,
    /// Optional language preset selector for workspace diagnostics when `path` is omitted.
    #[serde(default)]
    pub language: Option<String>,
    /// Query workspace-wide diagnostics via `workspace/diagnostic`.
    #[serde(default)]
    pub workspace: bool,
    /// Allow opt-in read-only grounding of regular files outside the workspace.
    #[serde(default)]
    pub allow_external_targets: bool,
    /// Optional severity filter.
    #[serde(default)]
    pub severity: Option<WireDiagnosticSeverity>,
    /// Optional language server executable override.
    #[serde(default)]
    pub server: Option<String>,
    /// Optional language server argument overrides.
    #[serde(default)]
    pub server_args: Vec<String>,
    /// Maximum returned diagnostics (capped at 1024).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Optional per-request timeout in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}
