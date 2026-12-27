//! Whether csharp-ls loaded a project, shown by an error that it must report.

use super::LiveLspClient;
use crate::lsp_live::{LspLiveError, uri::path_to_file_uri};
use rhumbly_core::{Language, RelativePath};
use serde_json::{Value, json};
use std::time::Instant;

/// Exists only in the server's memory, next to the document in question.
const PROBE_FILE: &str = "RhumblyLoadProbe.g.cs";
const PROBE_TEXT: &str = "class RhumblyLoadProbe { int value = \"\"; }\n";
/// Cannot convert `string` to `int`. Without its project the server does not know either type.
const PROBE_ERROR: &str = "CS0029";

impl LiveLspClient {
    /// csharp-ls announces a failed load as finished, still parses files, and then returns
    /// results that look clean. Other servers and languages are not asked.
    pub(super) fn confirm_project_loaded(
        &mut self,
        path: &RelativePath,
        deadline: Instant,
    ) -> Result<(), LspLiveError> {
        if !self.probes_project_load || Language::for_path(path) != Some(Language::CSharp) {
            return Ok(());
        }
        self.await_ready(deadline)?;
        let probe = match path.as_str().rsplit_once('/') {
            Some((folder, _)) => RelativePath::new(format!("{folder}/{PROBE_FILE}"))?,
            None => RelativePath::new(PROBE_FILE)?,
        };
        let uri = path_to_file_uri(&self.canonical_root, Some(&probe))?;
        self.send_notification(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": uri, "languageId": "csharp", "version": 1, "text": PROBE_TEXT,
            }}),
        )?;
        let answer = self.probe_answer(&uri, deadline);
        self.send_notification(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri}}),
        )?;
        let items = answer?;
        // Without any answer the folder can still belong to no project while the file is linked
        // into one.
        if reports_probe(&items, 0) || items.is_empty() && self.probe_inside(path, deadline)? {
            Ok(())
        } else {
            Err(LspLiveError::ProjectNotLoaded)
        }
    }

    /// Repeats the check at the end of the server's copy of the document, then restores it.
    fn probe_inside(
        &mut self,
        path: &RelativePath,
        deadline: Instant,
    ) -> Result<bool, LspLiveError> {
        let (uri, source) = self.load_document(path)?;
        let text = &source.text;
        let first_line = text.matches('\n').count() as u64 + 1;
        self.sync_document(path, &format!("{text}\n{PROBE_TEXT}"))?;
        let answer = self.probe_answer(&uri, deadline);
        self.sync_document(path, text)?;
        Ok(reports_probe(&answer?, first_line))
    }

    fn probe_answer(&mut self, uri: &str, deadline: Instant) -> Result<Vec<Value>, LspLiveError> {
        let mut answer = self.send_request_once(
            "textDocument/diagnostic",
            json!({"textDocument": {"uri": uri}}),
            deadline,
        )?;
        match answer["items"].take() {
            Value::Array(items) => Ok(items),
            _ => Ok(Vec::new()),
        }
    }
}

/// Whether the planted error is reported at or below `first_line`, not an error of the file.
fn reports_probe(items: &[Value], first_line: u64) -> bool {
    items.iter().any(|item| {
        item["code"] == PROBE_ERROR && item["range"]["start"]["line"].as_u64() >= Some(first_line)
    })
}
