//! Bounded request/response and notification handling.
use super::{LiveLspClient, PublishedDiagnostics, initialize::configuration_items};
use crate::lsp_live::{
    LspLiveError, LspRange,
    documents::bounded_text,
    resolve::extract_rpc_result,
    transport::{encode_frame, remaining_until},
    uri::uri_to_relative_path,
};
use serde_json::{Value, json};
use std::{
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

/// JSON-RPC `ContentModified`: the server's state changed (often still loading the project)
/// while computing the answer, and the LSP spec lets the client re-issue the request.
const CONTENT_MODIFIED: i64 = -32801;
const CONTENT_MODIFIED_BACKOFF: Duration = Duration::from_millis(100);
const MAX_CONTENT_MODIFIED_RETRIES: u32 = 8;
/// Least time that a re-issued request must have for its answer. A request that runs into the
/// deadline stops the server and hides the real error.
const MIN_ANSWER_TIME: Duration = Duration::from_millis(200);

const MAX_PROGRESS_NOTIFICATIONS: usize = 16_384;
const MAX_PUBLISHED_DOCS: usize = 256;
const MAX_NATIVE_DIAGNOSTIC_BYTES: usize = 64 * 1024;
const MAX_DIAGNOSTIC_META_BYTES: usize = 128;
const MAX_DIAGNOSTIC_MESSAGE_BYTES: usize = 2048;

#[derive(Default)]
pub(super) struct IncomingCounters {
    pub(super) skipped: usize,
    pub(super) chatter: usize,
}

impl LiveLspClient {
    pub(super) fn send_notification(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<(), LspLiveError> {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.send_message(&msg)
    }

    pub(super) fn request_deadline(&mut self) -> Result<Instant, LspLiveError> {
        Instant::now()
            .checked_add(self.config.limits.request_timeout)
            .ok_or_else(|| {
                self.terminate_child();
                LspLiveError::Protocol("request timeout overflows monotonic clock".to_owned())
            })
    }

    pub(super) fn send_request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Value, LspLiveError> {
        let deadline = self.request_deadline()?;
        self.send_request_until(method, params, deadline)
    }

    /// Sends a request and re-issues a read request on `ContentModified`, at most
    /// [`MAX_CONTENT_MODIFIED_RETRIES`] times and only while an answer that takes as long as
    /// the last one still arrives before the deadline. Lifecycle
    /// requests (`initialize`, `shutdown`) are sent exactly once.
    pub(super) fn send_request_until(
        &mut self,
        method: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<Value, LspLiveError> {
        let replayable = !matches!(method, "initialize" | "shutdown");
        if replayable {
            self.check_method_capability(method)?;
            self.await_ready(deadline)?;
        }
        let mut retries = 0;
        loop {
            let sent = Instant::now();
            match self.send_request_once(method, params.clone(), deadline) {
                Err(LspLiveError::RpcError {
                    code: CONTENT_MODIFIED,
                    ..
                }) if replayable
                    && retries < MAX_CONTENT_MODIFIED_RETRIES
                    && remaining_until(deadline).is_some_and(|left| {
                        left > CONTENT_MODIFIED_BACKOFF + sent.elapsed().max(MIN_ANSWER_TIME)
                    }) =>
                {
                    retries += 1;
                    std::thread::sleep(CONTENT_MODIFIED_BACKOFF);
                }
                result => return result,
            }
        }
    }

    pub(super) fn send_request_once(
        &mut self,
        method: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<Value, LspLiveError> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| LspLiveError::Protocol("request id overflow".to_owned()))?;
        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send_message_until(&msg, deadline)?;
        self.await_response_until(id, deadline)
    }

    fn send_message(&mut self, msg: &Value) -> Result<(), LspLiveError> {
        let deadline = self.request_deadline()?;
        self.send_message_until(msg, deadline)
    }

    fn send_message_until(&mut self, msg: &Value, deadline: Instant) -> Result<(), LspLiveError> {
        let frame = encode_frame(msg, &self.config.limits).inspect_err(|_| {
            self.terminate_child();
        })?;
        let remaining = remaining_until(deadline).ok_or_else(|| {
            self.terminate_child();
            LspLiveError::Timeout
        })?;
        let Some(writer) = self.writer.as_ref() else {
            return Err(LspLiveError::ServerExited);
        };
        let result = writer.send_frame(frame, remaining);
        result.map_err(|error| self.handle_write_error(error))
    }

    fn await_response_until(
        &mut self,
        expected_id: i64,
        deadline: Instant,
    ) -> Result<Value, LspLiveError> {
        let mut counters = IncomingCounters::default();

        loop {
            let remaining = remaining_until(deadline).ok_or_else(|| {
                self.terminate_child();
                LspLiveError::Timeout
            })?;

            let msg = match self.rx.recv_timeout(remaining) {
                Ok(Ok(msg)) => msg,
                Ok(Err(err)) => {
                    self.terminate_child();
                    return Err(err);
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.terminate_child();
                    return Err(LspLiveError::Timeout);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let error = self.server_exit_error();
                    self.terminate_child();
                    return Err(error);
                }
            };

            if let Some(result) =
                self.handle_incoming(msg, Some(expected_id), deadline, &mut counters)?
            {
                return result;
            }
        }
    }

    pub(super) fn handle_incoming(
        &mut self,
        msg: Value,
        expected_id: Option<i64>,
        deadline: Instant,
        counters: &mut IncomingCounters,
    ) -> Result<Option<Result<Value, LspLiveError>>, LspLiveError> {
        let method = msg.get("method").and_then(Value::as_str);
        let has_method = msg.get("method").is_some();
        let msg_id = msg.get("id");

        if has_method {
            if let Some(server_req_id) = msg_id.filter(|id| !id.is_null()) {
                let handled =
                    self.handle_server_request(method, server_req_id, &msg["params"], deadline)?;
                if handled {
                    return self.bump_chatter(&mut counters.chatter).map(|()| None);
                }
                return self.bump_skipped(&mut counters.skipped).map(|()| None);
            }
            if matches!(method, Some("textDocument/publishDiagnostics")) {
                self.record_published_diagnostics(&msg["params"]);
                return self.bump_chatter(&mut counters.chatter).map(|()| None);
            }
            if let Some(
                method @ ("$/progress"
                | "window/logMessage"
                | "window/showMessage"
                | "experimental/serverStatus"),
            ) = method
            {
                self.drop_reports_before_index(method, &msg["params"]);
                self.readiness.observe(method, &msg["params"])?;
                return self.bump_chatter(&mut counters.chatter).map(|()| None);
            }
            return self.bump_skipped(&mut counters.skipped).map(|()| None);
        }

        if expected_id.is_some() && msg_id.and_then(Value::as_i64) == expected_id {
            return Ok(Some(extract_rpc_result(msg)));
        }

        self.bump_skipped(&mut counters.skipped).map(|()| None)
    }

    fn handle_server_request(
        &mut self,
        method: Option<&str>,
        id: &Value,
        params: &Value,
        deadline: Instant,
    ) -> Result<bool, LspLiveError> {
        if method == Some("window/workDoneProgress/create") {
            self.readiness.announce_progress();
        }
        let (handled, body) = match method {
            Some(
                "window/workDoneProgress/create"
                | "client/registerCapability"
                | "client/unregisterCapability",
            ) => (true, json!({ "jsonrpc": "2.0", "id": id, "result": null })),
            Some("workspace/configuration") => (
                true,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": configuration_items(self.workspace_settings.as_ref(), params)
                }),
            ),
            // Rhumbly is preview-only: refuse server-initiated edits without failing the session.
            Some("workspace/applyEdit") => (
                true,
                json!({"jsonrpc": "2.0", "id": id, "result": {"applied": false, "failureReason": "Rhumbly is read-only"}}),
            ),
            Some("workspace/workspaceFolders") => {
                let (_, folder) = self.workspace_folder()?;
                (
                    true,
                    json!({ "jsonrpc": "2.0", "id": id, "result": [folder] }),
                )
            }
            _ => (
                false,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": "method not supported" }
                }),
            ),
        };
        self.send_message_until(&body, deadline)?;
        Ok(handled)
    }

    fn record_published_diagnostics(&mut self, params: &Value) {
        let Some(uri) = params.get("uri").and_then(Value::as_str) else {
            return;
        };
        let Ok(path) = uri_to_relative_path(&self.canonical_root, uri) else {
            return;
        };
        let Some(opened) = self.opened_docs.get(&path) else {
            return;
        };
        let version = match params.get("version") {
            None => None,
            Some(value) if value.is_null() => None,
            Some(value) => match value.as_i64() {
                Some(ver) => Some(ver),
                None => return,
            },
        };
        if version.is_some_and(|ver| ver != opened.version) {
            return;
        }
        let Some(items) = params.get("diagnostics").and_then(Value::as_array) else {
            return;
        };
        if !self.published.contains_key(&path)
            && self.published.len() >= MAX_PUBLISHED_DOCS
            && let Some(evict) = self.published.keys().next().cloned()
        {
            self.published.remove(&evict);
        }
        let cap = self.config.limits.max_targets.saturating_add(1);
        let mut native_bytes = if self.edit_capabilities.code_actions {
            MAX_NATIVE_DIAGNOSTIC_BYTES
        } else {
            0
        };
        let bounded_items = items
            .iter()
            .take(cap)
            .map(|item| {
                if native_bytes > 0
                    && let Ok(bytes) = serde_json::to_vec(item)
                    && bytes.len() <= native_bytes
                {
                    native_bytes -= bytes.len();
                    return item.clone();
                }
                compact_diagnostic_item(item)
            })
            .collect();
        self.published.insert(
            path,
            PublishedDiagnostics {
                items: bounded_items,
            },
        );
    }

    fn bump_chatter(&mut self, chatter: &mut usize) -> Result<(), LspLiveError> {
        *chatter += 1;
        if *chatter > MAX_PROGRESS_NOTIFICATIONS {
            self.terminate_child();
            return Err(LspLiveError::TooManyNotifications {
                limit: MAX_PROGRESS_NOTIFICATIONS,
            });
        }
        Ok(())
    }

    fn bump_skipped(&mut self, skipped: &mut usize) -> Result<(), LspLiveError> {
        *skipped += 1;
        if *skipped > self.config.limits.max_notifications_skipped {
            self.terminate_child();
            return Err(LspLiveError::TooManyNotifications {
                limit: self.config.limits.max_notifications_skipped,
            });
        }
        Ok(())
    }
}

fn compact_diagnostic_item(item: &Value) -> Value {
    let range = item
        .get("range")
        .and_then(|value| serde_json::from_value::<LspRange>(value.clone()).ok())
        .map_or(Value::Null, |range| {
            json!({
                "start": { "line": range.start.line, "character": range.start.character },
                "end": { "line": range.end.line, "character": range.end.character },
            })
        });
    let severity = match item.get("severity") {
        None | Some(Value::Null) => Value::Null,
        Some(value) => value.as_u64().map_or(Value::Bool(false), Value::from),
    };
    let code = match item.get("code") {
        Some(Value::String(text)) => Value::String(bounded_text(text, MAX_DIAGNOSTIC_META_BYTES)),
        Some(value) => value.as_i64().map_or(Value::Null, Value::from),
        None => Value::Null,
    };
    let source = item
        .get("source")
        .and_then(Value::as_str)
        .map_or(Value::Null, |text| {
            Value::String(bounded_text(text, MAX_DIAGNOSTIC_META_BYTES))
        });
    let message = item
        .get("message")
        .and_then(Value::as_str)
        .map_or(Value::Null, |text| {
            Value::String(bounded_text(text, MAX_DIAGNOSTIC_MESSAGE_BYTES))
        });
    json!({
        "range": range,
        "severity": severity,
        "code": code,
        "source": source,
        "message": message,
    })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::lsp_live::{
        LspClientConfig, LspDiagnosticOrigin, client::OpenedDoc, diagnostics::ground_diagnostics,
        documents::LoadedSource, uri::path_to_file_uri,
    };
    use rhumbly_core::RelativePath;
    use std::{collections::BTreeMap, fs, path::Path, sync::mpsc, time::Duration};

    #[test]
    fn workspace_configuration_resolves_each_section() {
        let settings = json!({
            "gopls": {"format": true},
            "rust-analyzer": {"check": {"command": "clippy"}},
            "literal.key": 42
        });
        let params = json!({"items": [
            {"section": "gopls"},
            {"section": "rust-analyzer.check.command", "scopeUri": "file:///project/src/main.rs"},
            {"section": "literal.key"},
            {"section": "missing"},
            {"section": ""},
            {},
            {"section": 4}
        ]});
        assert_eq!(
            configuration_items(Some(&settings), &params),
            vec![
                &settings["gopls"],
                &json!("clippy"),
                &json!(42),
                &Value::Null,
                &settings,
                &settings,
                &Value::Null
            ],
        );
        assert_eq!(configuration_items(None, &params), vec![&Value::Null; 7]);
    }

    fn dummy_client(root: &Path, max_targets: usize) -> LiveLspClient {
        let (_tx, rx) = mpsc::sync_channel(1);
        let mut config = LspClientConfig::new("rust");
        config.limits.max_targets = max_targets;
        LiveLspClient {
            workspace_settings: None,
            workspace_settings_hash: blake3::hash(b"null"),
            edit_capabilities: Default::default(),
            _server_cache: None,
            config,
            canonical_root: root.canonicalize().expect("canonicalize"),
            child: None,
            writer: None,
            rx,
            stderr_events: mpsc::channel().1,
            readiness: Default::default(),
            capabilities: Value::Null,
            next_id: 1,
            opened_docs: BTreeMap::new(),
            doc_use_seq: 0,
            probes_project_load: false,
            published: BTreeMap::new(),
            supports_workspace_diagnostics: None,
        }
    }

    #[test]
    fn publish_diagnostics_skips_unopened_docs_and_caps_and_strips_fields() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(dir.path().join("src")).expect("mkdir");
        let text = "fn main() {}\n";
        fs::write(dir.path().join("src/opened.rs"), text).expect("write opened");
        fs::write(dir.path().join("src/unopened.rs"), text).expect("write unopened");

        let mut client = dummy_client(dir.path(), 2);
        let opened = RelativePath::new("src/opened.rs").expect("rel");
        let unopened = RelativePath::new("src/unopened.rs").expect("rel");
        client.opened_docs.insert(
            opened.clone(),
            OpenedDoc {
                version: 1,
                hash: blake3::hash(text.as_bytes()),
                last_used: 1,
            },
        );

        let unopened_uri = path_to_file_uri(&client.canonical_root, Some(&unopened)).expect("uri");
        client.record_published_diagnostics(&json!({
            "uri": unopened_uri,
            "diagnostics": [{"range": {"start":{"line":0,"character":0},"end":{"line":0,"character":2}}, "message": "x"}]
        }));
        assert!(client.published.is_empty());

        let opened_uri = path_to_file_uri(&client.canonical_root, Some(&opened)).expect("uri");
        let big_code = "C".repeat(256);
        let big_source = "S".repeat(256);
        let big_message = "M".repeat(4096);
        let items: Vec<Value> = (0..5)
            .map(|_| {
                json!({
                    "range": {
                        "start": {"line": 0, "character": 0, "extra": 1},
                        "end": {"line": 0, "character": 2},
                        "extra": "drop-me"
                    },
                    "severity": 2,
                    "code": big_code,
                    "source": big_source,
                    "message": big_message,
                    "relatedInformation": [{"huge": "payload"}],
                    "data": {"blob": "drop-me"},
                    "tags": [1, 2],
                })
            })
            .collect();
        client.record_published_diagnostics(&json!({
            "uri": opened_uri,
            "diagnostics": items,
        }));

        let stored = &client.published[&opened].items;
        assert_eq!(stored.len(), 3);
        let first = &stored[0];
        assert!(first.get("relatedInformation").is_none());
        assert!(first.get("data").is_none());
        assert!(first.get("tags").is_none());
        assert!(first["range"].get("extra").is_none());
        assert_eq!(first["code"].as_str().expect("code").len(), 128);
        assert_eq!(first["source"].as_str().expect("source").len(), 128);
        assert_eq!(first["message"].as_str().expect("message").len(), 2048);

        let grounded = ground_diagnostics(
            &opened,
            &LoadedSource::new(text.to_owned()),
            stored,
            Some(LspDiagnosticOrigin::Push),
            client.config.limits.max_targets,
        )
        .expect("ground");
        assert!(grounded.truncated);
        assert_eq!(grounded.diagnostics.len(), 2);
    }

    #[test]
    fn handle_server_request_respects_outer_deadline() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut client = dummy_client(dir.path(), 10);
        client.config.limits.request_timeout = Duration::from_secs(30);
        let mut counters = IncomingCounters::default();
        let expired = Instant::now() - Duration::from_millis(10);
        let err = client
            .handle_incoming(
                json!({"jsonrpc":"2.0","id":1,"method":"workspace/configuration","params":{"items":[{}]}}),
                Some(99),
                expired,
                &mut counters,
            )
            .expect_err("expired outer deadline must time out");
        assert!(matches!(err, LspLiveError::Timeout));
    }
}
