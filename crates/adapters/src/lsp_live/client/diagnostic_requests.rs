//! Pull and push diagnostic requests for documents and workspaces.

use super::{LiveLspClient, rpc::IncomingCounters};
use crate::lsp_live::{
    LspDiagnosticOrigin, LspDiagnosticsResult, LspLiveError, diagnostics::ground_diagnostics,
    laravel_auth::forwarded_call_note, transport::remaining_until,
    workspace_ops::ground_workspace_diagnostics,
};
use rhumbly_core::{Language, RelativePath};
use serde_json::{Value, json};
use std::{
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

// Push servers can clear stale diagnostics immediately and publish the analysis afterward.
const EMPTY_PUSH_GRACE: Duration = Duration::from_millis(500);

impl LiveLspClient {
    /// Pulls diagnostics, falling back to notifications for the requested document.
    pub fn diagnostics(
        &mut self,
        path: &RelativePath,
    ) -> Result<LspDiagnosticsResult, LspLiveError> {
        let (uri, source) = self.load_document(path)?;
        let deadline = self.request_deadline()?;
        self.confirm_project_loaded(path, deadline)?;
        let (origin, items) = self.request_document_diagnostics(path, &uri, deadline)?;
        let mut result = ground_diagnostics(
            path,
            &source,
            &items,
            Some(origin),
            self.config.limits.max_targets,
        )?;
        for diagnostic in &mut result.diagnostics {
            diagnostic.note = forwarded_call_note(&self.canonical_root, &source.text, diagnostic);
        }
        Ok(result)
    }

    fn request_document_diagnostics(
        &mut self,
        path: &RelativePath,
        uri: &str,
        deadline: Instant,
    ) -> Result<(LspDiagnosticOrigin, Vec<Value>), LspLiveError> {
        let pulled = self.send_request_until(
            "textDocument/diagnostic",
            json!({"textDocument": {"uri": uri}}),
            deadline,
        );
        match pulled {
            Ok(mut response) => {
                let Some(Value::Array(items)) = response
                    .as_object_mut()
                    .and_then(|report| report.remove("items"))
                else {
                    return Err(LspLiveError::Protocol(
                        "expected a pull diagnostic report with items".into(),
                    ));
                };
                return Ok((LspDiagnosticOrigin::Pull, items));
            }
            Err(LspLiveError::RpcError { code: -32601, .. }) => {}
            Err(err) => return Err(err),
        }
        let deadline = if Language::for_path(path) == Some(Language::CSharp) {
            deadline
        } else {
            self.request_deadline()?
        };
        let published = self
            .receive_published_until(path, deadline)
            .inspect_err(|_| {
                self.terminate_child();
            })?;
        let Some(published) = published else {
            return Err(if self.server_reported_no_project() {
                LspLiveError::NoProject
            } else {
                LspLiveError::UnsupportedMethod
            });
        };
        Ok((LspDiagnosticOrigin::Push, published))
    }

    pub(super) fn receive_published_until(
        &mut self,
        path: &RelativePath,
        deadline: Instant,
    ) -> Result<Option<Vec<Value>>, LspLiveError> {
        self.receive_published_matching(path, deadline, None)
    }

    pub(super) fn receive_published_matching(
        &mut self,
        path: &RelativePath,
        deadline: Instant,
        matches: Option<&dyn Fn(&Value) -> bool>,
    ) -> Result<Option<Vec<Value>>, LspLiveError> {
        let mut counters = IncomingCounters::default();
        let mut empty_deadline = None;
        loop {
            if let Some(report) = self.published.get(path) {
                if report
                    .items
                    .iter()
                    .any(|item| matches.is_none_or(|predicate| predicate(item)))
                {
                    break;
                }
                if matches.is_none() {
                    empty_deadline
                        .get_or_insert_with(|| (Instant::now() + EMPTY_PUSH_GRACE).min(deadline));
                }
            }
            let receive_deadline = empty_deadline.unwrap_or(deadline);
            let Some(remaining) = remaining_until(receive_deadline) else {
                break;
            };
            match self.rx.recv_timeout(remaining) {
                Ok(Ok(message)) => {
                    self.handle_incoming(message, None, receive_deadline, &mut counters)?;
                }
                Ok(Err(err)) => return Err(err),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Err(self.server_exit_error()),
            }
        }
        Ok(self.published.get(path).map(|entry| entry.items.clone()))
    }

    /// Queries `workspace/diagnostic`, falling back cleanly when unsupported by server
    /// capabilities or when `-32601` (method not supported) is returned.
    pub fn workspace_diagnostics(&mut self) -> Result<LspDiagnosticsResult, LspLiveError> {
        if self.supports_workspace_diagnostics == Some(false) {
            return Ok(LspDiagnosticsResult {
                diagnostics: Vec::new(),
                rejected_diagnostics: 0,
                source: None,
                truncated: false,
                unsupported: true,
            });
        }
        let response =
            match self.send_request("workspace/diagnostic", json!({ "previousResultIds": [] })) {
                Ok(resp) => resp,
                Err(LspLiveError::RpcError { code: -32601, .. }) => {
                    return Ok(LspDiagnosticsResult {
                        diagnostics: Vec::new(),
                        rejected_diagnostics: 0,
                        source: None,
                        truncated: false,
                        unsupported: true,
                    });
                }
                Err(err) => return Err(err),
            };
        let result = ground_workspace_diagnostics(
            &self.canonical_root,
            &self.config.limits,
            self.config.allow_external_targets,
            response,
        )?;
        if self.config.language_id == Language::CSharp.as_str()
            && result.source.is_some()
            && result.diagnostics.is_empty()
            && result.rejected_diagnostics == 0
            && !result.truncated
        {
            // This request does not open a document that could confirm loading.
            return Err(LspLiveError::ProjectLoadUnconfirmed);
        }
        self.verify_locations_fresh(result.diagnostics.iter().map(|d| &d.location), None)?;
        Ok(result)
    }
}
