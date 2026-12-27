//! Read-only rename requests.

use super::{EditDocument, LiveLspClient, LspRenamePreview, dependency, validate_new_name};
use crate::lsp_live::{LspLiveError, LspRange, lsp_range_to_byte_range};
use rhumbly_core::RelativePath;
use serde_json::{Value, json};
use std::time::Instant;

impl LiveLspClient {
    /// Whether initialization advertised a rename provider.
    pub fn supports_rename(&self) -> bool {
        self.edit_capabilities.rename
    }

    /// Returns proposed changes for a rename at the canonical UTF-8 offset.
    pub fn rename_preview(
        &mut self,
        path: &RelativePath,
        offset: usize,
        new_name: &str,
        limit: usize,
    ) -> Result<LspRenamePreview, LspLiveError> {
        validate_new_name(new_name)?;
        if !self.supports_rename() {
            return Ok(LspRenamePreview {
                unsupported: true,
                ..Default::default()
            });
        }
        let doc = self.edit_document(path, offset, offset)?;
        let deadline = self.request_deadline()?;
        self.confirm_project_loaded(path, deadline)?;
        if !self.prepare_rename(&doc, deadline)? {
            self.verify_edit_document(&doc)?;
            return Ok(LspRenamePreview {
                rejected: true,
                ..Default::default()
            });
        }
        self.await_ready(deadline)?;
        let loaded_before = self.project_loaded(path);
        let response = self.send_request_until(
            "textDocument/rename",
            json!({"textDocument": {"uri": doc.uri}, "position": doc.range.start, "newName": new_name}),
            deadline,
        )?;
        let dependency_file = dependency::first_changed_file(&self.canonical_root, path, &response);
        if dependency_file.is_some() {
            self.verify_edit_document(&doc)?;
            return Ok(LspRenamePreview {
                rejected: true,
                dependency_file,
                ..Default::default()
            });
        }
        // Some servers answer a rename they cannot perform with an empty edit instead of null.
        let preview = self
            .ground_edit(&doc, &response, limit, true)?
            .filter(|preview| !preview.is_empty());
        self.verify_edit_document(&doc)?;
        Ok(LspRenamePreview {
            unsupported: false,
            rejected: preview.is_none(),
            dependency_file: None,
            // A load that started meanwhile can have cut the answer short.
            project_loaded: loaded_before
                .and_then(|before| Some(before && self.project_loaded(path)?)),
            preview,
        })
    }

    fn prepare_rename(
        &mut self,
        doc: &EditDocument<'_>,
        deadline: Instant,
    ) -> Result<bool, LspLiveError> {
        if !self.edit_capabilities.prepare_rename {
            return Ok(true);
        }
        let prepared = self.send_request_until(
            "textDocument/prepareRename",
            json!({"textDocument": {"uri": doc.uri}, "position": doc.range.start}),
            deadline,
        )?;
        valid_preparation(&doc.source, &prepared)
    }
}

fn valid_preparation(source: &str, value: &Value) -> Result<bool, LspLiveError> {
    if value.is_null() || value["defaultBehavior"] == false {
        return Ok(false);
    }
    if value["defaultBehavior"] == true {
        return Ok(true);
    }
    let range = value.get("range").unwrap_or(value);
    let range = serde_json::from_value::<LspRange>(range.clone())?;
    lsp_range_to_byte_range(source, range).ok_or(LspLiveError::InvalidPosition)?;
    Ok(true)
}
