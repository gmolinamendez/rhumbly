//! Filtered code actions and read-only document formatting.

use super::{LiveLspClient, LspCodeActionsPreview, LspFormatPreview, LspLiveError, LspRange};
use rhumbly_core::RelativePath;
use serde_json::{Value, json};

use super::unused_imports;

const QUICK_FIX: &str = "quickfix";
const ORGANIZE_IMPORTS: &str = "source.organizeImports";
const REMOVE_UNUSED_IMPORTS: &str = "source.removeUnusedImports";

impl LiveLspClient {
    /// Return only quick-fix proposals for the selected byte range.
    pub fn quick_fix_preview(
        &mut self,
        path: &RelativePath,
        start: usize,
        end: usize,
        limit: usize,
    ) -> Result<LspCodeActionsPreview, LspLiveError> {
        self.request_code_actions(path, start, Some(end), limit, Some(QUICK_FIX))
    }

    /// Preview source-wide import organization.
    pub fn organize_imports_preview(
        &mut self,
        path: &RelativePath,
        limit: usize,
    ) -> Result<LspCodeActionsPreview, LspLiveError> {
        self.request_code_actions(path, 0, None, limit, Some(ORGANIZE_IMPORTS))
    }

    pub(super) fn request_code_actions(
        &mut self,
        path: &RelativePath,
        start: usize,
        end: Option<usize>,
        limit: usize,
        kind: Option<&str>,
    ) -> Result<LspCodeActionsPreview, LspLiveError> {
        let kinds = self.requested_action_kinds(kind);
        let unsupported =
            !self.edit_capabilities.code_actions || (kind.is_some() && kinds.is_empty());
        let fallback = kind.filter(|kind| unused_imports::supported(path, Some(kind)));
        if unsupported && fallback.is_none() {
            return Ok(LspCodeActionsPreview {
                unsupported: true,
                ..Default::default()
            });
        }
        let mut doc = self.edit_document(path, start, end.unwrap_or(start))?;
        if end.is_none() {
            doc.range.end =
                crate::lsp_live::byte_offset_to_utf16_position(&doc.source, doc.source.len())
                    .ok_or(LspLiveError::InvalidPosition)?;
        }
        let deadline = self.request_deadline()?;
        self.await_ready(deadline)?;
        let diagnostics = if kind == Some(ORGANIZE_IMPORTS) {
            Vec::new()
        } else {
            self.action_diagnostics(&doc, deadline, kind == Some(QUICK_FIX), None)?
        };
        if kind == Some(QUICK_FIX) {
            doc.range = diagnostic_envelope(&diagnostics).unwrap_or(doc.range);
        }
        let mut result = if unsupported {
            LspCodeActionsPreview {
                unsupported: true,
                ..Default::default()
            }
        } else {
            self.server_actions(&doc, &diagnostics, &kinds, limit, deadline)?
        };
        if let Some(kind) = fallback
            && !result.truncated
            && !result.actions.iter().any(|action| {
                action
                    .preview
                    .as_ref()
                    .is_some_and(|preview| !preview.edits.is_empty())
            })
        {
            let diagnostics = if kind == ORGANIZE_IMPORTS {
                let matches = |diagnostic: &Value| {
                    rhumbly_core::language_for_path(doc.path)
                        .is_some_and(|language| unused_imports::is_unused(language, diagnostic))
                };
                self.action_diagnostics(&doc, deadline, true, Some(&matches))?
            } else {
                diagnostics
            };
            self.unused_import_actions(&doc, &diagnostics, kind, limit, deadline, &mut result)?;
        }
        self.verify_edit_document(&doc)?;
        Ok(result)
    }

    fn server_actions(
        &mut self,
        doc: &super::EditDocument<'_>,
        diagnostics: &[Value],
        kinds: &[&str],
        limit: usize,
        deadline: std::time::Instant,
    ) -> Result<LspCodeActionsPreview, LspLiveError> {
        let mut context = json!({"diagnostics": diagnostics, "triggerKind": 1});
        if !kinds.is_empty() {
            context["only"] = json!(kinds);
        }
        let response = self.send_request_until(
            "textDocument/codeAction",
            json!({"textDocument":{"uri":doc.uri},"range":doc.range,"context":context}),
            deadline,
        )?;
        let items = match &response {
            Value::Null => &[][..],
            Value::Array(items) => items,
            _ => {
                return Err(LspLiveError::Protocol(
                    "expected a code action array or null".into(),
                ));
            }
        };
        let mut matching = items.iter().filter(|item| {
            kinds.is_empty()
                || item["kind"].as_str().is_some_and(|actual| {
                    kinds
                        .iter()
                        .any(|requested| contains_kind(requested, actual))
                })
        });
        self.preview_actions(doc, &mut matching, limit, deadline)
    }

    fn requested_action_kinds<'a>(&self, kind: Option<&'a str>) -> Vec<&'a str> {
        let Some(kind) = kind else { return Vec::new() };
        let Some(advertised) =
            self.capabilities["codeActionProvider"]["codeActionKinds"].as_array()
        else {
            return vec![kind];
        };
        let advertised = || advertised.iter().filter_map(Value::as_str);
        let mut kinds = Vec::new();
        if advertised().any(|supported| {
            supported.is_empty() || contains_kind(supported, kind) || contains_kind(kind, supported)
        }) {
            kinds.push(kind);
        }
        // Some servers advertise unused-import removal separately from sorting and combining.
        if kind == ORGANIZE_IMPORTS
            && advertised().any(|supported| contains_kind(REMOVE_UNUSED_IMPORTS, supported))
        {
            kinds.push(REMOVE_UNUSED_IMPORTS);
        }
        kinds
    }

    /// Preview the formatting edits for a workspace file.
    pub fn format_preview(
        &mut self,
        path: &RelativePath,
        limit: usize,
    ) -> Result<LspFormatPreview, LspLiveError> {
        if self
            .check_method_capability("textDocument/formatting")
            .is_err()
        {
            return Ok(LspFormatPreview {
                unsupported: true,
                ..Default::default()
            });
        }
        let doc = self.edit_document(path, 0, 0)?;
        let deadline = self.request_deadline()?;
        self.await_ready(deadline)?;
        let edits = self.send_request_until(
            "textDocument/formatting",
            json!({"textDocument":{"uri":doc.uri},"options":{"tabSize":4,"insertSpaces":true}}),
            deadline,
        )?;
        let preview = if edits.is_null() {
            None
        } else if edits.is_array() {
            self.preview_edit(&doc, &json!({"changes":{(doc.uri.as_str()):edits}}), limit)?
        } else {
            return Err(LspLiveError::Protocol(
                "expected formatting edits or null".into(),
            ));
        };
        self.verify_edit_document(&doc)?;
        Ok(LspFormatPreview {
            unsupported: false,
            preview,
        })
    }
}

fn contains_kind(parent: &str, child: &str) -> bool {
    child == parent
        || child
            .strip_prefix(parent)
            .is_some_and(|tail| tail.starts_with('.'))
}

fn diagnostic_envelope(diagnostics: &[Value]) -> Option<LspRange> {
    diagnostics
        .iter()
        .filter_map(|item| serde_json::from_value::<LspRange>(item["range"].clone()).ok())
        .reduce(|first, next| LspRange {
            start: first.start.min(next.start),
            end: first.end.max(next.end),
        })
}
