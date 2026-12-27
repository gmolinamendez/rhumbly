//! Pyright lists the files of a workspace after it starts to answer.
//!
//! Until then references and renames cover only the open file. It says when the list is complete
//! in a log message, not in a progress notification.

use std::time::{Duration, Instant};

/// Longest wait for the list. The log level of a project can hide the message.
const LONGEST_WAIT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) enum FileListing {
    /// Another server, or none of its messages arrived.
    #[default]
    Unknown,
    Running(Instant),
    Done,
}

impl FileListing {
    pub(super) fn log_message(&mut self, message: &str) {
        let message = message.trim();
        let started = message.contains("yright language server") && message.ends_with("starting");
        let listed = message.starts_with("Found ")
            && (message.ends_with(" source files") || message.ends_with(" source file"))
            || message.starts_with("No source files found");
        match self {
            Self::Unknown if started => *self = Self::Running(Instant::now()),
            Self::Running(_) if listed => *self = Self::Done,
            _ => {}
        }
    }

    pub(super) fn is_done(&self) -> bool {
        matches!(self, Self::Done)
    }

    /// When to answer without the list: halfway to the deadline at the latest.
    pub(super) fn wait_until(&self, now: Instant, deadline: Instant) -> Option<Instant> {
        let Self::Running(since) = self else {
            return None;
        };
        let half = now + deadline.saturating_duration_since(now) / 2;
        Some(half.min(*since + LONGEST_WAIT))
    }
}
