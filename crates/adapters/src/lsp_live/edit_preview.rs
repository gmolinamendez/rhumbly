//! Read-only grounding for server-proposed workspace edits.

mod overlap;
mod rename_lines;
mod result;

pub use result::{LspEditPreview, LspPreviewEdit, LspUnsupportedOperation};

use super::{
    LIVE_LSP_EXTRACTOR, LspLimits, LspLiveError, LspRange,
    documents::LoadedSource,
    encoding::lsp_range_to_byte_range,
    external::{GroundedUri, TargetScope, read_grounded_file},
    uri::decode_file_uri,
};
use rhumbly_core::{Certainty, RelativePath, without_verbatim_prefix};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

const MAX_FILES: usize = 32;
const MAX_ITEMS: usize = 256;
const MAX_REPLACEMENT_BYTES: usize = 16 * 1024;
const MAX_PREVIEW_BYTES: usize = 64 * 1024;
const MAX_TOTAL_SOURCE_BYTES: usize = 16 * 1024 * 1024;

pub(super) fn ground_workspace_edit(
    root: &Path,
    limits: &LspLimits,
    response: &Value,
    opened_document: &dyn Fn(&RelativePath) -> Option<(blake3::Hash, i64)>,
    scope: TargetScope,
    revision: &str,
    rename: bool,
) -> Result<LspEditPreview, LspLiveError> {
    let mut grounder = Grounder {
        root,
        limits,
        opened_document,
        scope,
        revision,
        rename,
        files: BTreeMap::new(),
        groups_left: MAX_ITEMS,
        items_left: limits.max_targets.min(MAX_ITEMS),
        source_bytes_left: MAX_TOTAL_SOURCE_BYTES,
        // Reserve space for the fixed envelope, separators and metadata.
        output_bytes_left: MAX_PREVIEW_BYTES.saturating_sub(512),
        result: LspEditPreview {
            edits: Vec::new(),
            unsupported_operations: Vec::new(),
            rejected_targets: 0,
            certainty: Certainty::Unresolved,
            truncated: false,
        },
    };
    grounder.visit(response)?;
    overlap::reject_overlapping(&mut grounder.result);
    if rename {
        rename_lines::add(&mut grounder.result, &grounder.files)?;
    }
    Ok(grounder.result)
}

struct Grounder<'a> {
    root: &'a Path,
    limits: &'a LspLimits,
    opened_document: &'a dyn Fn(&RelativePath) -> Option<(blake3::Hash, i64)>,
    scope: TargetScope,
    revision: &'a str,
    rename: bool,
    files: BTreeMap<GroundedUri, Option<LoadedSource>>,
    groups_left: usize,
    items_left: usize,
    source_bytes_left: usize,
    output_bytes_left: usize,
    result: LspEditPreview,
}

impl Grounder<'_> {
    fn visit(&mut self, response: &Value) -> Result<(), LspLiveError> {
        if response.is_null() {
            return Ok(());
        }
        let object = response
            .as_object()
            .ok_or_else(|| LspLiveError::Protocol("expected WorkspaceEdit or null".to_owned()))?;
        // LSP gives documentChanges precedence when both representations exist.
        if let Some(changes) = object.get("documentChanges") {
            let changes = changes.as_array().ok_or_else(|| {
                LspLiveError::Protocol("expected WorkspaceEdit documentChanges array".to_owned())
            })?;
            for change in changes {
                if !self.take_group() {
                    break;
                }
                self.visit_document_change(change);
            }
        } else if let Some(changes) = object.get("changes") {
            let changes = changes.as_object().ok_or_else(|| {
                LspLiveError::Protocol("expected WorkspaceEdit changes object".to_owned())
            })?;
            for (uri, edits) in changes {
                if !self.take_group() {
                    break;
                }
                self.visit_edits(uri, None, edits);
            }
        }
        Ok(())
    }

    fn visit_document_change(&mut self, change: &Value) {
        if let Some(kind) = change.get("kind") {
            let operation = match kind.as_str() {
                Some("create") => LspUnsupportedOperation::Create,
                Some("rename") => LspUnsupportedOperation::Rename,
                Some("delete") => LspUnsupportedOperation::Delete,
                _ => {
                    self.result.rejected_targets += 1;
                    return;
                }
            };
            if self.take_item() && self.reserve_output(9) {
                self.result.unsupported_operations.push(operation);
            }
            return;
        }
        let Some(document) = change.get("textDocument") else {
            self.result.rejected_targets += 1;
            return;
        };
        let (Some(uri), Some(edits)) = (
            document.get("uri").and_then(Value::as_str),
            change.get("edits"),
        ) else {
            self.result.rejected_targets += 1;
            return;
        };
        self.visit_edits(uri, document.get("version"), edits);
    }

    fn visit_edits(&mut self, uri: &str, version: Option<&Value>, edits: &Value) {
        let Some(edits) = edits.as_array() else {
            self.result.rejected_targets += 1;
            return;
        };
        if edits.is_empty() {
            return;
        }
        if self.items_left == 0 {
            self.result.truncated = true;
            return;
        }
        let Ok(target) = self.scope.resolve(self.root, uri) else {
            self.reject_edits(edits.len());
            return;
        };
        // External navigation can canonicalize ancestors. Edit previews reject aliases.
        if let GroundedUri::External(path) = &target
            && decode_file_uri(uri).ok().as_deref() != Some(without_verbatim_prefix(path))
        {
            self.reject_edits(edits.len());
            return;
        }
        self.load_source(&target);
        let grounded = self.files.get(&target).and_then(Option::as_ref);
        if grounded.is_none_or(|source| !self.matches_open_document(&target, version, source)) {
            self.reject_edits(edits.len());
            return;
        }
        for edit in edits {
            if !self.take_item() {
                break;
            }
            self.visit_edit(&target, edit);
        }
    }

    fn load_source(&mut self, target: &GroundedUri) {
        if self.files.contains_key(target) {
            return;
        }
        if self.files.len() == MAX_FILES {
            self.result.truncated = true;
            return;
        }
        let cap = self.source_bytes_left.min(self.limits.max_message_bytes);
        let source = match read_grounded_file(self.root, target, cap) {
            Ok(text) => {
                self.source_bytes_left -= text.len();
                Some(LoadedSource::new(text))
            }
            Err(LspLiveError::MessageTooLarge { .. }) => {
                self.result.truncated = true;
                None
            }
            Err(_) => None,
        };
        self.files.insert(target.clone(), source);
    }

    fn matches_open_document(
        &self,
        target: &GroundedUri,
        version: Option<&Value>,
        source: &LoadedSource,
    ) -> bool {
        let version = version.filter(|version| !version.is_null());
        if let GroundedUri::Workspace(path) = target
            && let Some((hash, opened_version)) = (self.opened_document)(path)
        {
            return source.hash == hash.to_hex().as_str()
                && version.is_none_or(|version| version.as_i64() == Some(opened_version));
        }
        // gopls and Phpactor send version 0 for a file that they read from disk.
        version.is_none_or(|version| version.as_i64() == Some(0))
    }

    fn visit_edit(&mut self, target: &GroundedUri, value: &Value) {
        let Some(new_text) = value.get("newText").and_then(Value::as_str) else {
            self.result.rejected_targets += 1;
            return;
        };
        if new_text.len() > MAX_REPLACEMENT_BYTES {
            self.result.truncated = true;
            return;
        }
        let grounded = self.files.get(target).and_then(Option::as_ref);
        let Some((source, range, byte_range)) = grounded.and_then(|source| {
            let range = LspRange::deserialize(value.get("range")?).ok()?;
            Some((source, range, lsp_range_to_byte_range(&source.text, range)?))
        }) else {
            self.result.rejected_targets += 1;
            return;
        };
        let (path, external_path) = match target {
            GroundedUri::Workspace(path) => (Some(path.clone()), None),
            GroundedUri::External(path) => (None, path.to_str().map(str::to_owned)),
        };
        let edit = LspPreviewEdit {
            path,
            external: external_path.is_some(),
            byte_range,
            line: self.rename.then(|| u64::from(range.start.line) + 1),
            resulting_line: None,
            file_hash: source.hash.clone(),
            revision: if external_path.is_some() {
                "external"
            } else {
                self.revision
            }
            .to_owned(),
            external_path,
            new_text: new_text.to_owned(),
            extractor: LIVE_LSP_EXTRACTOR,
            certainty: Certainty::Inferred,
        };
        if let Ok(encoded) = serde_json::to_vec(&edit)
            && self.reserve_output(encoded.len() + 1)
        {
            self.result.edits.push(edit);
            self.result.certainty = Certainty::Inferred;
        } else {
            self.result.truncated = true;
        }
    }

    fn reserve_output(&mut self, bytes: usize) -> bool {
        if bytes > self.output_bytes_left {
            self.result.truncated = true;
            return false;
        }
        self.output_bytes_left -= bytes;
        true
    }

    fn reject_edits(&mut self, count: usize) {
        let rejected = count.min(self.items_left);
        self.items_left -= rejected;
        self.result.rejected_targets += rejected;
        self.result.truncated |= rejected < count;
    }

    fn take_group(&mut self) -> bool {
        take_slot(&mut self.groups_left, &mut self.result.truncated)
    }

    fn take_item(&mut self) -> bool {
        take_slot(&mut self.items_left, &mut self.result.truncated)
    }
}

fn take_slot(slots: &mut usize, truncated: &mut bool) -> bool {
    if *slots == 0 {
        *truncated = true;
        return false;
    }
    *slots -= 1;
    true
}
