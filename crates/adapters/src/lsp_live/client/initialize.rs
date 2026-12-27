//! Language server initialization and workspace configuration.

use super::{LiveLspClient, edit_ops, tsserver};
use crate::lsp_live::LspLiveError;
use serde_json::{Value, json};

impl LiveLspClient {
    pub(super) fn initialize(&mut self) -> Result<(), LspLiveError> {
        let (root_uri, folder) = self.workspace_folder()?;
        let mut params = json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "workspaceFolders": [folder],
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "window": { "workDoneProgress": true },
                "experimental": { "serverStatusNotification": true },
                "workspace": {
                    "workspaceFolders": true,
                    "configuration": true,
                    "workspaceEdit": { "documentChanges": true },
                    "symbol": { "dynamicRegistration": false },
                    "diagnostic": { "refreshSupport": false }
                },
                "textDocument": {
                    "synchronization": {
                        "didSave": false,
                        "willSave": false,
                        "willSaveWaitUntil": false
                    },
                    "definition": { "linkSupport": true },
                    "implementation": { "linkSupport": true },
                    "typeDefinition": { "linkSupport": true },
                    "callHierarchy": { "dynamicRegistration": false },
                    "typeHierarchy": { "dynamicRegistration": false },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                    "rename": { "prepareSupport": true },
                    "codeAction": {
                        "codeActionLiteralSupport": { "codeActionKind": { "valueSet": ["", "quickfix", "refactor", "source", "source.organizeImports", "source.fixAll"] } },
                        "isPreferredSupport": true,
                        "disabledSupport": true,
                        "dataSupport": true,
                        "resolveSupport": { "properties": ["edit"] }
                    },
                    "diagnostic": { "tagSupport": { "valueSet": [1, 2] } },
                    "publishDiagnostics": { "dataSupport": true, "versionSupport": true, "tagSupport": { "valueSet": [1, 2] } }
                }
            }
        });
        if let Some(options) = &self.config.initialization_options
            && let Some(obj) = params.as_object_mut()
        {
            obj.insert("initializationOptions".to_owned(), options.clone());
        }
        let init_response = self.send_request("initialize", params)?;
        self.readiness.rust_analyzer |= init_response["serverInfo"]["name"] == "rust-analyzer";
        // Phpactor always indexes the workspace first, but a cold start announces it late.
        if init_response["serverInfo"]["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("phpactor"))
        {
            self.readiness.announce_progress();
        }
        // typescript-language-server does not name itself, and a launcher can hide its name.
        if init_response["serverInfo"]["name"].is_null()
            && tsserver::is_script_language(&self.config.language_id)
        {
            self.readiness.projects.get_or_insert_default();
        }
        self.probes_project_load = init_response["serverInfo"]["name"] == "csharp-ls";
        self.capabilities = init_response["capabilities"].clone();
        self.edit_capabilities =
            edit_ops::EditCapabilities::from_server(&init_response["capabilities"]);
        self.supports_workspace_diagnostics = init_response
            .get("capabilities")
            .and_then(Value::as_object)
            .filter(|caps| !caps.is_empty())
            .map(|caps| {
                caps.get("diagnosticProvider")
                    .and_then(|provider| provider.get("workspaceDiagnostics"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            });
        self.send_notification("initialized", json!({}))
    }

    /// Reloads workspace settings and notifies the server only when they change.
    ///
    /// Initialization options take effect when a new server starts.
    pub fn reload_workspace_settings(&mut self) -> Result<(), LspLiveError> {
        let settings =
            rhumbly_workspace::load_lsp_settings(&self.canonical_root, &self.config.language_id)?;
        let hash = settings_hash(&settings)?;
        if hash != self.workspace_settings_hash {
            self.send_notification(
                "workspace/didChangeConfiguration",
                json!({ "settings": settings }),
            )?;
            self.workspace_settings = settings;
            self.workspace_settings_hash = hash;
        }
        Ok(())
    }
}

pub(super) fn settings_hash(settings: &Option<Value>) -> Result<blake3::Hash, LspLiveError> {
    Ok(blake3::hash(&serde_json::to_vec(settings)?))
}

const MAX_CONFIG_ITEMS: usize = 256;
const MAX_CONFIG_RESPONSE_BYTES: usize = 32 * 1024;

/// Settings are workspace-wide. The scope URI does not select or read any file.
pub(super) fn configuration_items<'a>(
    settings: Option<&'a Value>,
    params: &Value,
) -> Vec<&'a Value> {
    let mut used_bytes = 0usize;
    params
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_CONFIG_ITEMS)
        .map(|item| {
            let resolved = settings
                .and_then(|root| match item.as_object()?.get("section") {
                    None | Some(Value::Null) => Some(root),
                    Some(Value::String(section)) if section.is_empty() => Some(root),
                    Some(Value::String(section)) => root.get(section).or_else(|| {
                        section
                            .split('.')
                            .try_fold(root, |value, key| value.get(key))
                    }),
                    _ => None,
                })
                .unwrap_or(&Value::Null);
            if resolved.is_null() {
                return &Value::Null;
            }
            let item_bytes = serde_json::to_vec(resolved).map_or(usize::MAX, |buf| buf.len());
            if used_bytes.saturating_add(item_bytes) > MAX_CONFIG_RESPONSE_BYTES {
                return &Value::Null;
            }
            used_bytes += item_bytes;
            resolved
        })
        .collect()
}
