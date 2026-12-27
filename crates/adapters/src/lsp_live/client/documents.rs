//! Live document requests and diagnostics fallback.

use super::{LiveLspClient, OpenedDoc};
use crate::lsp_live::{
    LspDocumentSymbolResult, LspHoverResult, LspLiveError,
    documents::LoadedSource,
    encoding::byte_offset_to_utf16_position,
    external::GroundedUri,
    inspection::{SymbolGrounder, ground_hover},
    uri::{path_to_file_uri, read_workspace_file, uri_to_relative_path},
};
use rhumbly_core::RelativePath;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MAX_OPENED_DOCS: usize = 256;

impl LiveLspClient {
    /// Synchronizes a workspace document with the server using `didOpen` or `didChange`.
    pub fn sync_document(&mut self, path: &RelativePath, text: &str) -> Result<(), LspLiveError> {
        let hash = blake3::hash(text.as_bytes());
        self.doc_use_seq = self.doc_use_seq.saturating_add(1);
        let seq = self.doc_use_seq;

        if let Some(doc) = self.opened_docs.get_mut(path) {
            if doc.hash == hash {
                doc.last_used = seq;
                return Ok(());
            }
            let next_version = doc
                .version
                .checked_add(1)
                .ok_or_else(|| LspLiveError::Protocol("document version overflow".to_owned()))?;
            let uri = path_to_file_uri(&self.canonical_root, Some(path))?;
            let params = json!({
                "textDocument": { "uri": uri, "version": next_version },
                "contentChanges": [{ "text": text }],
            });
            self.send_notification("textDocument/didChange", params)?;
            if let Some(doc) = self.opened_docs.get_mut(path) {
                doc.version = next_version;
                doc.hash = hash;
                doc.last_used = seq;
            }
            self.published.remove(path);
            return Ok(());
        }

        if self.opened_docs.len() >= MAX_OPENED_DOCS {
            self.evict_lru_document()?;
        }
        let uri = path_to_file_uri(&self.canonical_root, Some(path))?;
        let _ = uri_to_relative_path(&self.canonical_root, &uri)?;
        let params = json!({
            "textDocument": {
                "uri": uri,
                "languageId": self.config.language_id,
                "version": 1,
                "text": text,
            }
        });
        self.send_notification("textDocument/didOpen", params)?;
        if let Some(projects) = &mut self.readiness.projects {
            projects.opened(&self.canonical_root.join(path.as_str()));
        }
        self.opened_docs.insert(
            path.clone(),
            OpenedDoc {
                version: 1,
                hash,
                last_used: seq,
            },
        );
        self.published.remove(path);
        Ok(())
    }

    fn evict_lru_document(&mut self) -> Result<(), LspLiveError> {
        let Some(evict_path) = self
            .opened_docs
            .iter()
            .min_by_key(|(_, doc)| doc.last_used)
            .map(|(path, _)| path.clone())
        else {
            return Ok(());
        };
        self.close_opened_doc(&evict_path)
    }

    /// Closes any previously opened documents whose on-disk contents changed, failed to read,
    /// or were deleted since they were last synced, optionally skipping `except`.
    pub fn reconcile_opened_docs(
        &mut self,
        except: Option<&RelativePath>,
    ) -> Result<(), LspLiveError> {
        let candidates: Vec<(RelativePath, blake3::Hash)> = self
            .opened_docs
            .iter()
            .filter(|(path, _)| except != Some(*path))
            .map(|(path, doc)| (path.clone(), doc.hash))
            .collect();
        for (path, expected_hash) in candidates {
            let still_matches = read_workspace_file(
                &self.canonical_root,
                &path,
                self.config.limits.max_message_bytes,
            )
            .is_ok_and(|text| blake3::hash(text.as_bytes()) == expected_hash);
            if !still_matches {
                self.close_opened_doc(&path)?;
            }
        }
        Ok(())
    }

    fn close_opened_doc(&mut self, path: &RelativePath) -> Result<(), LspLiveError> {
        let uri = path_to_file_uri(&self.canonical_root, Some(path))?;
        self.send_notification(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        )?;
        self.opened_docs.remove(path);
        self.published.remove(path);
        Ok(())
    }
    /// Queries normalized hover text and its optional verified source range.
    pub fn hover(
        &mut self,
        path: &RelativePath,
        offset: usize,
    ) -> Result<LspHoverResult, LspLiveError> {
        let (uri, source) = self.load_document(path)?;
        let position = byte_offset_to_utf16_position(&source.text, offset)
            .ok_or(LspLiveError::InvalidPosition)?;
        let response = self.send_request(
            "textDocument/hover",
            json!({"textDocument": {"uri": uri}, "position": position}),
        )?;
        ground_hover(path, source, response)
    }

    /// Queries flat or hierarchical document symbols with bounded grounding.
    pub fn document_symbols(
        &mut self,
        path: &RelativePath,
    ) -> Result<LspDocumentSymbolResult, LspLiveError> {
        let (uri, source) = self.load_document(path)?;
        let response = self.send_request(
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": uri}}),
        )?;
        let items = match &response {
            Value::Null => &[][..],
            Value::Array(items) => items.as_slice(),
            _ => {
                return Err(LspLiveError::Protocol(
                    "expected document symbol array or null".into(),
                ));
            }
        };
        let mut grounder = SymbolGrounder {
            root: &self.canonical_root,
            path,
            max_file_bytes: self.config.limits.max_message_bytes,
            max_symbols: self.config.limits.max_targets,
            allow_external_targets: self.config.allow_external_targets,
            files: BTreeMap::from([(GroundedUri::Workspace(path.clone()), source)]),
            visited: 0,
            rejected: 0,
            truncated: false,
        };
        let symbols = grounder.symbols(items, 0)?;
        Ok(LspDocumentSymbolResult {
            symbols,
            rejected_symbols: grounder.rejected,
            truncated: grounder.truncated,
        })
    }

    pub(super) fn load_document(
        &self,
        path: &RelativePath,
    ) -> Result<(String, LoadedSource), LspLiveError> {
        let uri = path_to_file_uri(&self.canonical_root, Some(path))?;
        let source = read_workspace_file(
            &self.canonical_root,
            path,
            self.config.limits.max_message_bytes,
        )?;
        self.check_opened_source(path, &source)?;
        Ok((uri, LoadedSource::new(source)))
    }

    pub(super) fn check_opened_source(
        &self,
        path: &RelativePath,
        text: &str,
    ) -> Result<(), LspLiveError> {
        if let Some(doc) = self.opened_docs.get(path)
            && doc.hash != blake3::hash(text.as_bytes())
        {
            return Err(LspLiveError::SourceChanged);
        }
        Ok(())
    }
}
