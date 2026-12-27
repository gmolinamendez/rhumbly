//! Shared semantic result shapes for unavailable live operations.

use crate::WireSemanticOperation;
use rhumbly_adapters::lsp_live::{LspLiveError, LspReason};
use serde_json::{Value, json};

/// Builds the normal empty payload for the selected operation (or diagnostics).
pub fn unavailable_lsp_result(
    operation: Option<WireSemanticOperation>,
    reason: LspReason,
) -> Value {
    use WireSemanticOperation::*;
    let unsupported = reason == LspReason::UnsupportedMethod;
    let mut result = match operation {
        None => {
            json!({"diagnostics": [], "rejected_diagnostics": 0, "source": null, "truncated": false})
        }
        Some(Hover) => json!({"hover": null}),
        Some(Symbols) => json!({"symbols": [], "rejected_symbols": 0, "truncated": false}),
        Some(WorkspaceSymbols) => json!({"symbols": [], "rejected_targets": 0, "truncated": false}),
        Some(CallHierarchy) => json!({"items": [], "incoming": [], "outgoing": [],
            "rejected_targets": 0, "certainty": "unresolved", "truncated": false}),
        Some(TypeHierarchy) => json!({"items": [], "supertypes": [], "subtypes": [],
            "rejected_targets": 0, "certainty": "unresolved", "truncated": false}),
        Some(Rename) => json!({"preview": null, "unsupported": unsupported, "rejected": false}),
        Some(Format) => json!({"preview":null,"unsupported":unsupported}),
        Some(CodeActions | QuickFix | OrganizeImports) => {
            json!({"actions": [], "unsupported": unsupported, "truncated": false})
        }
        Some(Definition | References | Implementation | TypeDefinition) => {
            json!({"locations": [], "rejected_targets": 0, "certainty": "unresolved", "truncated": false})
        }
    };
    if operation.is_none() && unsupported {
        result["unsupported"] = json!(true);
    }
    result["reason"] = json!(reason);
    let message = match reason {
        LspReason::Loading => Some(
            "Language server is still loading; increase --timeout or use the MCP/daemon warm pool."
                .to_owned(),
        ),
        LspReason::ProjectNotLoaded if operation.is_none() => Some(
            "the language server did not load the project, or the file belongs to none, so this is not a clean result"
                .to_owned(),
        ),
        LspReason::ProjectNotLoaded => Some(LspLiveError::ProjectNotLoaded.to_string()),
        LspReason::ProjectLoadUnconfirmed => Some(LspLiveError::ProjectLoadUnconfirmed.to_string()),
        LspReason::ServerMissingRuntime => Some(LspLiveError::ServerMissingRuntime.to_string()),
        LspReason::ServerCacheUnwritable => Some(LspLiveError::ServerCacheUnwritable.to_string()),
        _ => None,
    };
    if let Some(message) = message {
        result["message"] = json!(message);
    }
    result
}

/// Adds the reason to a successful empty or capability-gated result.
pub fn annotate_lsp_result(mut result: Value, no_project: bool) -> Value {
    if result["unsupported"] == true {
        result["reason"] = json!(LspReason::UnsupportedMethod);
    } else if no_project
        && result.as_object().is_some_and(|fields| {
            fields.iter().all(|(name, value)| match name.as_str() {
                "hover" | "preview" => value.is_null(),
                "locations" | "items" | "incoming" | "outgoing" | "supertypes" | "subtypes"
                | "symbols" | "actions" | "diagnostics" => {
                    value.as_array().is_some_and(Vec::is_empty)
                }
                _ => true,
            })
        })
    {
        result["reason"] = json!(LspReason::NoProject);
    }
    result
}
