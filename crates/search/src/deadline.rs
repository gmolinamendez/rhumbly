use std::time::{Duration, Instant};

/// Wall-clock limit checked between file reads and result steps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Deadline(Option<Instant>);

impl Deadline {
    /// A deadline `timeout` from now. A timeout too large to represent never expires.
    pub(crate) fn after(timeout: Duration) -> Self {
        Self(Instant::now().checked_add(timeout))
    }

    pub(crate) fn remaining(self) -> Duration {
        self.0.map_or(Duration::MAX, |limit| {
            limit.saturating_duration_since(Instant::now())
        })
    }

    pub(crate) fn expired(self) -> bool {
        self.0.is_some_and(|limit| Instant::now() >= limit)
    }
}
