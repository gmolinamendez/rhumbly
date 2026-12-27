//! Foreground watcher. Events are hints. A periodic metadata reconcile is the backstop.

use crate::{IndexError, ReconcileReason, WatchEvent, reconcile_once};
use notify::RecursiveMode;
use notify::Watcher;
use rhumbly_core::RelativePath;
use std::{
    collections::HashSet,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

const MAX_INTERVAL: Duration = Duration::from_secs(60);
const FAILURE_LIMIT: u32 = 10;

/// Bounds for [`watch`](watch).
pub struct WatchOptions {
    /// Quiet period that collapses watcher events into one cycle.
    pub debounce: Duration,
    /// Time between metadata reconciles when no event arrived.
    pub reconcile: Duration,
    /// Walk and extraction limits for each cycle.
    pub limits: crate::IndexLimits,
}

impl WatchOptions {
    /// Builds options with the default index limits.
    pub fn new(debounce: Duration, reconcile: Duration) -> Result<Self, IndexError> {
        validate(debounce, reconcile)?;
        Ok(Self {
            debounce,
            reconcile,
            limits: crate::IndexLimits::default(),
        })
    }
}

/// Watches `start` until `stop` is set. The writer lock is held for the whole call.
pub fn watch(
    start: &Path,
    options: &WatchOptions,
    stop: &AtomicBool,
    mut emit: impl FnMut(WatchEvent),
    mut diagnose: impl FnMut(&str),
) -> Result<(), IndexError> {
    validate(options.debounce, options.reconcile)?;
    let workspace = discover_checked(start)?;
    let root = workspace.root.clone();
    let index_dir = workspace.index_dir();
    let _lock = crate::lock_index(&index_dir)?;
    let (sender, receiver) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = sender.send(event);
    })
    .map_err(|source| IndexError::Watch {
        path: root.clone(),
        source,
    })?;
    watcher
        .watch(&root, RecursiveMode::Recursive)
        .map_err(|source| IndexError::Watch {
            path: root.clone(),
            source,
        })?;

    let mut hints = HashSet::new();
    let mut window = None;
    let mut last_reconcile = Instant::now();
    let mut failures = 0_u32;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let wait = wait_for(&hints, window, last_reconcile, options);
        match receiver.recv_timeout(wait) {
            Ok(Ok(event)) => {
                if event.need_rescan() {
                    window = window.or(Some(Instant::now()));
                }
                for path in event.paths {
                    if remember(&root, &index_dir, &path, &mut hints) && window.is_none() {
                        window = Some(Instant::now());
                    }
                }
            }
            Ok(Err(error)) => diagnose(&error.to_string()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(IndexError::WatchStopped),
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let due_event = window.is_some_and(|started| started.elapsed() >= options.debounce);
        let due_interval = last_reconcile.elapsed() >= options.reconcile;
        if !due_event && !due_interval {
            continue;
        }
        let reason = if due_event && !hints.is_empty() {
            ReconcileReason::Event
        } else {
            ReconcileReason::Interval
        };
        let hinted: Vec<_> = hints.iter().cloned().collect();
        match reconcile_once(start, &hinted, reason, &options.limits) {
            Ok(Some(event)) => {
                for warning in &event.maintenance_warnings {
                    diagnose(warning);
                }
                emit(event);
                failures = 0;
            }
            Ok(None) => failures = 0,
            Err(error) => {
                let fatal = matches!(
                    error,
                    IndexError::NotIndexed | IndexError::RootMismatch { .. }
                ) || failures + 1 >= FAILURE_LIMIT;
                if fatal {
                    return Err(error);
                }
                diagnose(&error.to_string());
                failures += 1;
            }
        }
        hints.clear();
        window = None;
        last_reconcile = Instant::now();
    }
}

fn validate(debounce: Duration, reconcile: Duration) -> Result<(), IndexError> {
    if debounce > MAX_INTERVAL || reconcile.is_zero() || reconcile > MAX_INTERVAL {
        return Err(IndexError::WatchInterval);
    }
    Ok(())
}

fn wait_for(
    hints: &HashSet<RelativePath>,
    window: Option<Instant>,
    last_reconcile: Instant,
    options: &WatchOptions,
) -> Duration {
    let until_reconcile = options.reconcile.saturating_sub(last_reconcile.elapsed());
    if hints.is_empty() {
        return until_reconcile.min(Duration::from_millis(200));
    }
    let started = window.unwrap_or_else(Instant::now);
    options
        .debounce
        .saturating_sub(started.elapsed())
        .min(until_reconcile)
}

fn remember(root: &Path, index_dir: &Path, path: &Path, hints: &mut HashSet<RelativePath>) -> bool {
    if path.starts_with(index_dir) {
        return false;
    }
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let Some(text) = relative.to_str() else {
        return false;
    };
    let text = text.replace('\\', "/");
    if text.is_empty() {
        return false;
    }
    RelativePath::new(text)
        .map(|path| hints.insert(path))
        .unwrap_or(false)
}

/// Opens the workspace and refuses to watch before a generation exists.
fn discover_checked(start: &Path) -> Result<rhumbly_workspace::Workspace, IndexError> {
    let workspace = rhumbly_workspace::discover(start)?;
    if !workspace.index_dir().is_dir() {
        return Err(IndexError::NotIndexed);
    }
    Ok(workspace)
}
