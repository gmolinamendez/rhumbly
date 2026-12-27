//! Read-only rename and code action requests.

mod dependency;
mod diagnostics;
mod health_previews;
mod name;
mod rename;
mod results;
mod unused_imports;

pub use name::validate_new_name;
pub use results::{
    LspCodeActionPreview, LspCodeActionsPreview, LspFormatPreview, LspRenamePreview,
};

use super::LiveLspClient;
use crate::lsp_live::{
    LspLiveError, LspRange, byte_offset_to_utf16_position,
    edit_preview::{LspEditPreview, ground_workspace_edit},
    external::TargetScope,
    uri::{path_to_file_uri, read_workspace_file},
};
use rhumbly_core::{RelativePath, Revision};
use serde_json::Value;
use std::time::Instant;

const MAX_ACTION_BYTES: usize = 128 * 1024;
const MAX_ACTIONS: usize = 32;

#[derive(Default)]
pub(super) struct EditCapabilities {
    rename: bool,
    prepare_rename: bool,
    pub(super) code_actions: bool,
    resolve_actions: bool,
    pull_diagnostics: bool,
}

impl EditCapabilities {
    pub(super) fn from_server(capabilities: &Value) -> Self {
        let rename = &capabilities["renameProvider"];
        let actions = &capabilities["codeActionProvider"];
        Self {
            rename: rename == true || rename.is_object(),
            prepare_rename: rename["prepareProvider"] == true,
            code_actions: actions == true || actions.is_object(),
            resolve_actions: actions["resolveProvider"] == true,
            pull_diagnostics: capabilities["diagnosticProvider"].is_object(),
        }
    }
}

struct EditDocument<'a> {
    path: &'a RelativePath,
    source: String,
    uri: String,
    range: LspRange,
    revision: Option<Revision>,
}

impl LiveLspClient {
    /// Returns code actions for a canonical UTF-8 range. Equal offsets select a point.
    pub fn code_actions_preview(
        &mut self,
        path: &RelativePath,
        start: usize,
        end: usize,
        limit: usize,
    ) -> Result<LspCodeActionsPreview, LspLiveError> {
        self.request_code_actions(path, start, Some(end), limit, None)
    }

    fn preview_actions<'a>(
        &mut self,
        doc: &EditDocument<'_>,
        items: &mut impl Iterator<Item = &'a Value>,
        limit: usize,
        deadline: Instant,
    ) -> Result<LspCodeActionsPreview, LspLiveError> {
        let count = limit.min(MAX_ACTIONS);
        let mut result = LspCodeActionsPreview::default();
        let mut remaining_bytes = MAX_ACTION_BYTES;
        for item in items.take(count) {
            let action = self.preview_action(doc, item, limit, deadline)?;
            let bytes = serde_json::to_vec(&action)?.len() + 1;
            if bytes > remaining_bytes {
                result.truncated = true;
                break;
            }
            remaining_bytes -= bytes;
            result.truncated |= action.preview.as_ref().is_some_and(|edit| edit.truncated);
            result.actions.push(action);
        }
        result.truncated |= items.next().is_some();
        Ok(result)
    }

    fn preview_action(
        &mut self,
        doc: &EditDocument<'_>,
        item: &Value,
        limit: usize,
        deadline: Instant,
    ) -> Result<LspCodeActionPreview, LspLiveError> {
        let title = item["title"]
            .as_str()
            .ok_or_else(|| LspLiveError::Protocol("code action is missing its title".into()))?;
        let original_command = command_id(item);
        let resolved = if self.edit_capabilities.resolve_actions
            && item["edit"].is_null()
            && item["disabled"].is_null()
            && !item["command"].is_string()
        {
            Some(self.send_request_until("codeAction/resolve", item.clone(), deadline)?)
        } else {
            None
        };
        let edit = resolved
            .as_ref()
            .map_or(&item["edit"], |action| &action["edit"]);
        let command = resolved.as_ref().and_then(command_id).or(original_command);
        Ok(LspCodeActionPreview {
            title: title.to_owned(),
            kind: item["kind"].as_str().map(str::to_owned),
            is_preferred: item["isPreferred"].as_bool(),
            disabled_reason: item["disabled"]["reason"].as_str().map(str::to_owned),
            command_not_executed: command.map(str::to_owned),
            source: None,
            synthesized_from_diagnostic: None,
            preview: self.preview_edit(doc, edit, limit)?,
        })
    }

    fn edit_document<'a>(
        &self,
        path: &'a RelativePath,
        start: usize,
        end: usize,
    ) -> Result<EditDocument<'a>, LspLiveError> {
        if start > end {
            return Err(LspLiveError::InvalidPosition);
        }
        let source = read_workspace_file(
            &self.canonical_root,
            path,
            self.config.limits.max_message_bytes,
        )?;
        self.check_opened_source(path, &source)?;
        let position = |offset| {
            byte_offset_to_utf16_position(&source, offset).ok_or(LspLiveError::InvalidPosition)
        };
        Ok(EditDocument {
            path,
            range: LspRange {
                start: position(start)?,
                end: position(end)?,
            },
            source,
            uri: path_to_file_uri(&self.canonical_root, Some(path))?,
            revision: rhumbly_workspace::discover(&self.canonical_root)?.revision,
        })
    }

    fn preview_edit(
        &self,
        doc: &EditDocument<'_>,
        edit: &Value,
        limit: usize,
    ) -> Result<Option<LspEditPreview>, LspLiveError> {
        self.ground_edit(doc, edit, limit, false)
    }

    fn ground_edit(
        &self,
        doc: &EditDocument<'_>,
        edit: &Value,
        limit: usize,
        rename: bool,
    ) -> Result<Option<LspEditPreview>, LspLiveError> {
        if edit.is_null() {
            return Ok(None);
        }
        let mut limits = self.config.limits;
        limits.max_targets = limits.max_targets.min(limit);
        let opened = |path: &RelativePath| {
            self.opened_docs
                .get(path)
                .map(|entry| (entry.hash, entry.version))
        };
        ground_workspace_edit(
            &self.canonical_root,
            &limits,
            edit,
            &opened,
            TargetScope::new(
                &self.canonical_root,
                doc.path,
                self.config.allow_external_targets,
            ),
            doc.revision.as_ref().map_or("worktree", Revision::as_str),
            rename,
        )
        .map(Some)
    }

    fn verify_edit_document(&self, doc: &EditDocument<'_>) -> Result<(), LspLiveError> {
        let current = read_workspace_file(
            &self.canonical_root,
            doc.path,
            self.config.limits.max_message_bytes,
        )?;
        if current != doc.source {
            return Err(LspLiveError::SourceChanged);
        }
        Ok(())
    }
}

fn command_id(item: &Value) -> Option<&str> {
    item["command"]
        .as_str()
        .or_else(|| item["command"]["command"].as_str())
}
