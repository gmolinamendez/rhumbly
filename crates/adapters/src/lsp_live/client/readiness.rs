//! Track initial project loading on the same stream as ordinary LSP traffic.

use super::{
    LiveLspClient, file_listing::FileListing, project_loads::ProjectLoads, rpc::IncomingCounters,
};
use crate::lsp_live::{LspLiveError, transport::remaining_until};
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

const SETTLE: Duration = Duration::from_millis(100);
/// Longest wait for work that a server announced with a progress token to begin.
const ANNOUNCED: Duration = Duration::from_secs(2);
const MAX_TOKENS: usize = 256;
const MAX_TOKEN_BYTES: usize = 256;

#[derive(Default)]
pub(super) struct Readiness {
    pub(super) rust_analyzer: bool,
    ready: bool,
    quiescent: bool,
    health: Option<String>,
    began: bool,
    /// When the server first asked for a progress token. Phpactor starts to index later.
    announced: Option<Instant>,
    tokens: ProgressTokens,
    /// The server always indexes the workspace after the handshake, but can announce it late.
    pub(super) indexes_workspace: bool,
    no_project: bool,
    files: FileListing,
    /// Set for servers that load a project per opened file instead of once.
    pub(super) projects: Option<ProjectLoads>,
}

/// Work that the server reported as started and not yet as finished.
#[derive(Default)]
pub(super) struct ProgressTokens(HashSet<Value>);

impl ProgressTokens {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn observe(&mut self, params: &Value) -> Result<(), LspLiveError> {
        let token = &params["token"];
        if !token.is_i64() && !token.as_str().is_some_and(|s| s.len() <= MAX_TOKEN_BYTES) {
            return Ok(());
        }
        match params["value"]["kind"].as_str() {
            Some("begin") => {
                self.0.insert(token.clone());
                if self.0.len() > MAX_TOKENS {
                    return Err(LspLiveError::TooManyNotifications { limit: MAX_TOKENS });
                }
            }
            Some("end") => {
                self.0.remove(token);
            }
            _ => {}
        }
        Ok(())
    }
}

impl Readiness {
    pub(super) fn observe(&mut self, method: &str, params: &Value) -> Result<(), LspLiveError> {
        match method {
            "experimental/serverStatus" if self.rust_analyzer => {
                self.quiescent = params["quiescent"] == true;
                self.health = params["health"]
                    .as_str()
                    .filter(|health| matches!(*health, "ok" | "warning" | "error"))
                    .map(str::to_owned);
                self.note_no_project(&params["message"]);
            }
            "window/showMessage" | "window/logMessage" if self.rust_analyzer => {
                self.note_no_project(&params["message"]);
            }
            "window/logMessage" => {
                if let Some(message) = params["message"].as_str() {
                    self.files.log_message(message);
                }
            }
            "$/progress" if !self.rust_analyzer => {
                if let Some(projects) = &mut self.projects {
                    projects.progress(params)?;
                } else if !self.ready {
                    self.tokens.observe(params)?;
                    self.began |= !self.tokens.is_empty();
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn announce_progress(&mut self) {
        self.announced.get_or_insert_with(Instant::now);
    }

    fn note_no_project(&mut self, message: &Value) {
        self.no_project |= message.as_str().is_some_and(|message| {
            let message = message.to_ascii_lowercase();
            message.contains("failed to discover workspace") || message.contains("no cargo.toml")
        });
    }

    fn complete(&self) -> bool {
        if self.rust_analyzer {
            self.quiescent
        } else if self.files.is_done() {
            true
        } else {
            self.began && self.tokens.is_empty()
        }
    }
}

impl LiveLspClient {
    pub(super) fn await_ready(&mut self, deadline: Instant) -> Result<(), LspLiveError> {
        if self.readiness.projects.is_some() {
            return self.await_project_load(deadline);
        }
        if self.readiness.ready {
            return Ok(());
        }
        let now = Instant::now();
        let settle = now + SETTLE;
        let mut counters = IncomingCounters::default();
        while !self.readiness.complete() {
            let wait_until = if let Some(listed) = self.readiness.files.wait_until(now, deadline) {
                listed
            } else if self.readiness.rust_analyzer
                || self.readiness.indexes_workspace
                || self.readiness.began
            {
                deadline
            } else if let Some(announced) = self.readiness.announced {
                deadline.min(announced + ANNOUNCED)
            } else {
                settle.min(deadline)
            };
            if self.receive_until(wait_until, deadline, &mut counters)? {
                continue;
            }
            if wait_until < deadline {
                break;
            }
            return Err(if self.readiness.no_project {
                LspLiveError::NoProject
            } else {
                LspLiveError::Loading
            });
        }
        self.readiness.ready = true;
        Ok(())
    }

    /// Handles one message. Returns `false` when none arrives before `until`.
    pub(super) fn receive_until(
        &mut self,
        until: Instant,
        deadline: Instant,
        counters: &mut IncomingCounters,
    ) -> Result<bool, LspLiveError> {
        let received = match remaining_until(until) {
            Some(wait) => self.rx.recv_timeout(wait),
            None => Err(RecvTimeoutError::Timeout),
        };
        match received {
            Ok(Ok(message)) => {
                self.handle_incoming(message, None, deadline, counters)?;
                Ok(true)
            }
            Ok(Err(error)) => Err(error),
            Err(RecvTimeoutError::Disconnected) => Err(self.server_exit_error()),
            Err(RecvTimeoutError::Timeout) => Ok(false),
        }
    }

    /// Last reported rust-analyzer health, when the server sent it.
    pub fn server_health(&self) -> Option<&str> {
        self.readiness.health.as_deref()
    }

    /// Whether the server reported that it could not discover a project.
    pub fn server_reported_no_project(&self) -> bool {
        self.readiness.no_project
    }
}
