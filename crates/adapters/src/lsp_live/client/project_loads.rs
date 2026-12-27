//! Project loading of the TypeScript server, which loads a project when its first file opens.
//!
//! Until a load ends, the server answers from the open file alone. It reports a load with
//! work-done progress, but only for a project that has a config file.

use super::{LiveLspClient, readiness::ProgressTokens, rpc::IncomingCounters};
use crate::lsp_live::{LspLiveError, transport::remaining_until};
use rhumbly_core::RelativePath;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Longest wait for the first file of a project to start a load.
const FIRST_LOAD: Duration = Duration::from_secs(2);
/// Wait when no load is expected. A running server reports one within a few milliseconds.
const NO_LOAD: Duration = Duration::from_millis(100);
const CONFIG_FILES: [&str; 2] = ["tsconfig.json", "jsconfig.json"];

#[derive(Default)]
pub(super) struct ProjectLoads {
    running: ProgressTokens,
    /// How long the latest opened file may still take to start a load.
    expected: Option<Duration>,
    /// Config of the latest opened file, which a load is credited to.
    current: Option<PathBuf>,
    /// Configs of the opened files, and whether a load of each one ended.
    ended: HashMap<PathBuf, bool>,
}

impl ProjectLoads {
    pub(super) fn opened(&mut self, file: &Path) {
        self.current = nearest_config(file);
        let is_new = self
            .current
            .as_ref()
            .is_some_and(|config| !self.ended.contains_key(config));
        self.expected = Some(if is_new { FIRST_LOAD } else { NO_LOAD });
        if let Some(config) = &self.current {
            self.ended.entry(config.clone()).or_insert(false);
        }
    }

    pub(super) fn progress(&mut self, params: &Value) -> Result<(), LspLiveError> {
        let was_running = !self.running.is_empty();
        self.running.observe(params)?;
        if !self.running.is_empty() {
            self.expected = None;
        } else if was_running && let Some(config) = &self.current {
            self.ended.insert(config.clone(), true);
        }
        Ok(())
    }

    fn confirmed(&self, file: &Path) -> bool {
        self.running.is_empty()
            && nearest_config(file).is_some_and(|config| self.ended.get(&config) == Some(&true))
    }
}

fn nearest_config(file: &Path) -> Option<PathBuf> {
    file.ancestors().skip(1).find_map(|folder| {
        CONFIG_FILES
            .map(|name| folder.join(name))
            .into_iter()
            .find(|config| config.is_file())
    })
}

impl LiveLspClient {
    /// Whether the project of `path` finished loading, for servers that load per project.
    pub(super) fn project_loaded(&self, path: &RelativePath) -> Option<bool> {
        let loads = self.readiness.projects.as_ref()?;
        Some(loads.confirmed(&self.canonical_root.join(path.as_str())))
    }

    /// Waits for a load to start when one is expected, then for every load to end.
    pub(super) fn await_project_load(&mut self, deadline: Instant) -> Result<(), LspLiveError> {
        let mut counters = IncomingCounters::default();
        // Leave at least half of the time for the answer when no load starts.
        let half = remaining_until(deadline).unwrap_or_default() / 2;
        let started = Instant::now();
        while let Some(loads) = &self.readiness.projects {
            let until = match loads.expected {
                _ if !loads.running.is_empty() => deadline,
                Some(limit) => started + limit.min(half),
                None => break,
            };
            if self.receive_until(until, deadline, &mut counters)? {
                continue;
            }
            if until == deadline {
                return Err(LspLiveError::Loading);
            }
            if let Some(loads) = &mut self.readiness.projects {
                loads.expected = None;
            }
        }
        Ok(())
    }
}
