//! Drain stderr without retaining or exposing server logs.

use super::LiveLspClient;
use crate::lsp_live::LspLiveError;
use std::{
    io::Read,
    process::ChildStderr,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

/// What the stderr watcher saw; the first event decides the exit reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StderrEvent {
    /// rustup reported that rust-analyzer is not installed for the toolchain.
    MissingComponent,
    /// The .NET host could not find a runtime for the server.
    MissingRuntime,
    /// stderr closed without such an error.
    Closed,
}

/// Bound on waiting for the watcher after the server exits; stderr closes with
/// the process, so this only covers a slow watcher thread.
const EXIT_REASON_WAIT: Duration = Duration::from_millis(250);

pub(super) fn watch(mut stderr: ChildStderr) -> std::io::Result<Receiver<StderrEvent>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("rhumbly-lsp-stderr".into())
        .spawn(move || {
            let mut buffer = [0; 4096];
            let mut tail = Vec::new();
            while let Ok(count) = stderr.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                tail.extend_from_slice(&buffer[..count]);
                let text = String::from_utf8_lossy(&tail);
                if text.lines().any(|line| {
                    line.starts_with("error:")
                        && line.contains("rust-analyzer")
                        && (line.contains("is not installed")
                            || line.contains("Unknown binary")
                            || line.contains("not available")
                            || line.contains("is not applicable"))
                }) {
                    let _ = tx.try_send(StderrEvent::MissingComponent);
                }
                if text
                    .lines()
                    .any(|line| line == "You must install or update .NET to run this application.")
                {
                    let _ = tx.try_send(StderrEvent::MissingRuntime);
                }
                // Retain enough context for a known error crossing a read boundary.
                if tail.len() > 512 {
                    tail.drain(..tail.len() - 512);
                }
            }
            let _ = tx.try_send(StderrEvent::Closed);
        })?;
    Ok(rx)
}

impl LiveLspClient {
    pub(super) fn handle_write_error(&mut self, error: LspLiveError) -> LspLiveError {
        let error = match &error {
            LspLiveError::ServerExited => self.server_exit_error(),
            LspLiveError::Io(io) if io.kind() == std::io::ErrorKind::BrokenPipe => {
                self.server_exit_error()
            }
            _ => error,
        };
        self.terminate_child();
        error
    }

    pub(super) fn server_exit_error(&self) -> LspLiveError {
        match self.stderr_events.recv_timeout(EXIT_REASON_WAIT) {
            Ok(StderrEvent::MissingComponent) => LspLiveError::ServerMissingComponent,
            Ok(StderrEvent::MissingRuntime) => LspLiveError::ServerMissingRuntime,
            Ok(StderrEvent::Closed) | Err(_) => LspLiveError::ServerExited,
        }
    }
}
