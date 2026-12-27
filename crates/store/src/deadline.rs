//! Wall-clock deadline for read queries.

use crate::StoreError;
use rusqlite::Connection;
use std::{
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::Duration,
};

/// Interrupts the running statement of a connection when the deadline passes.
///
/// SQLite ignores an interrupt that arrives while no statement runs, so callers must also
/// check their own clock between statements. Dropping the guard stops the watchdog thread
/// and waits for it, so no interrupt can fire afterwards.
pub(crate) struct Watchdog {
    cancel: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Watchdog {
    /// Starts a thread that interrupts `connection` after `timeout`.
    pub(crate) fn start(connection: &Connection, timeout: Duration) -> Result<Self, StoreError> {
        let handle = connection.get_interrupt_handle();
        let (cancel, wait) = mpsc::channel::<()>();
        let thread = thread::Builder::new()
            .name("rhumbly-query-deadline".to_owned())
            .spawn(move || {
                if wait.recv_timeout(timeout) == Err(RecvTimeoutError::Timeout) {
                    handle.interrupt();
                }
            })
            .map_err(StoreError::Watchdog)?;
        Ok(Self {
            cancel: Some(cancel),
            thread: Some(thread),
        })
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        drop(self.cancel.take());
        if let Some(thread) = self.thread.take() {
            // The thread only waits and interrupts; a join error carries no data to report.
            let _ = thread.join();
        }
    }
}
