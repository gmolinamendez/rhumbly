use std::sync::{Condvar, Mutex};

struct PoolInner {
    active: usize,
    shutting_down: bool,
}

pub(super) struct WorkerPool {
    max: usize,
    state: Mutex<PoolInner>,
    idle: Condvar,
}

impl WorkerPool {
    pub(super) fn new(max: usize) -> Self {
        Self {
            max,
            state: Mutex::new(PoolInner {
                active: 0,
                shutting_down: false,
            }),
            idle: Condvar::new(),
        }
    }

    pub(super) fn try_acquire(&self) -> bool {
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        if guard.shutting_down || guard.active >= self.max {
            return false;
        }
        guard.active += 1;
        true
    }

    pub(super) fn release(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.active = guard.active.saturating_sub(1);
            if guard.active == 0 {
                self.idle.notify_all();
            }
        }
    }

    pub(super) fn begin_shutdown(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.shutting_down = true;
        }
    }

    pub(super) fn wait_idle(&self) {
        if let Ok(mut guard) = self.state.lock() {
            while guard.active > 0 {
                match self.idle.wait(guard) {
                    Ok(next) => guard = next,
                    Err(_) => break,
                }
            }
        }
    }
}
