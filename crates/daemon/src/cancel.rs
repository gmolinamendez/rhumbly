use crate::DaemonError;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Tracks active in-flight requests and their cooperative cancellation flags.
#[derive(Debug, Default)]
pub struct CancellationRegistry {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl CancellationRegistry {
    /// Creates an empty cancellation registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `request_id` as in-flight and returns a guard that removes it on drop.
    pub fn register(&self, request_id: &str) -> Result<CancellationGuard<'_>, DaemonError> {
        let flag = Arc::new(AtomicBool::new(false));
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active.contains_key(request_id) {
            return Err(DaemonError::DuplicateRequestId(request_id.to_owned()));
        }
        active.insert(request_id.to_owned(), Arc::clone(&flag));
        Ok(CancellationGuard {
            registry: self,
            request_id: request_id.to_owned(),
            flag,
        })
    }

    /// Marks `request_id` as cancelled. Returns `true` if that request was active.
    pub fn cancel(&self, request_id: &str) -> bool {
        let active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(flag) = active.get(request_id) {
            flag.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    /// Returns the number of currently active in-flight requests.
    pub fn active_count(&self) -> usize {
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    fn remove(&self, request_id: &str) {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        active.remove(request_id);
    }
}

/// RAII handle that unregisters a request when it completes or unwinds.
pub struct CancellationGuard<'a> {
    registry: &'a CancellationRegistry,
    request_id: String,
    flag: Arc<AtomicBool>,
}

impl CancellationGuard<'_> {
    /// Returns the shared cancellation flag for polling.
    pub fn flag(&self) -> &Arc<AtomicBool> {
        &self.flag
    }

    /// Returns whether cancellation has been requested for this execution.
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

impl Drop for CancellationGuard<'_> {
    fn drop(&mut self) {
        self.registry.remove(&self.request_id);
    }
}
