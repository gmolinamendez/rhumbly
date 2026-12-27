mod ops;
mod semantic;
mod validate;

use crate::{
    DaemonError,
    wire::{DiagnosticsParams, ResponsePayload},
};
use ops::{
    authorize_lsp, effective_lsp_timeout, normalize_limit, resolve_target_and_preset,
    resolve_trust_for_preset, run_diagnostics_op,
};
use rhumbly_adapters::lsp_live::{
    LiveLspClient, LspClientConfig, LspLimits, LspLiveError, ServerTrust, read_workspace_file,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use validate::validate_diagnostics_params;

const MAX_LSP_SESSIONS: usize = 7;
const POOL_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

/// Pool key identifying a warm language server instance.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LspSessionKey {
    /// LSP document language identifier (for example, `"rust"` or `"go"`).
    pub language_id: String,
    /// Resolved executable path.
    pub command: String,
    /// Exact argument vector passed to the server binary.
    pub args: Vec<String>,
}

#[derive(Default)]
struct PoolState {
    entries: BTreeMap<LspSessionKey, Arc<Mutex<Option<LiveLspClient>>>>,
    last_used: BTreeMap<LspSessionKey, u64>,
    use_seq: u64,
}

/// Workspace and trust policy for a daemon or embedded LSP request.
pub struct LspRequestConfig<'a> {
    /// Canonical workspace root. A pool serves a single workspace.
    pub repo_root: &'a Path,
    /// Upper bound on per-exchange timeouts.
    pub request_timeout: Duration,
    /// Permit starting trusted language servers.
    pub trust_lsp: bool,
    /// Permit explicitly selected server executables or arguments.
    pub allow_lsp_server_override: bool,
    /// Permit read-only grounding of external regular files.
    pub allow_external_targets: bool,
}

/// Bounded LRU pool of warm [`LiveLspClient`] sessions keyed by language and server command.
#[derive(Default)]
pub struct LspPool {
    state: Mutex<PoolState>,
    repo_root: OnceLock<PathBuf>,
}

impl Drop for LspPool {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

impl LspPool {
    /// Creates an empty warm LSP session pool.
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_repo_root(&self, repo_root: &Path) -> Result<(), DaemonError> {
        if self.repo_root.get_or_init(|| repo_root.to_owned()) != repo_root {
            return Err(DaemonError::InvalidRequest(
                "LSP pool is pinned to a different workspace".to_owned(),
            ));
        }
        Ok(())
    }

    /// Returns the number of currently live pooled LSP child sessions.
    pub fn session_count(&self) -> usize {
        let entries: Vec<_> = {
            let state = lock_state(&self.state);
            state.entries.values().cloned().collect()
        };
        entries
            .iter()
            .filter(|entry| {
                entry
                    .lock()
                    .map(|mut guard| guard.as_mut().is_some_and(LiveLspClient::is_alive))
                    .unwrap_or(false)
            })
            .count()
    }

    /// Returns the OS PID of a live pooled session matching `(language_id, command, args)`.
    pub fn session_pid(&self, language_id: &str, command: &str, args: &[String]) -> Option<u32> {
        let key = LspSessionKey {
            language_id: language_id.to_owned(),
            command: command.to_owned(),
            args: args.to_vec(),
        };
        let entry = {
            let state = lock_state(&self.state);
            state.entries.get(&key).cloned()
        }?;
        let mut guard = entry.lock().ok()?;
        let client = guard.as_mut()?;
        client.is_alive().then(|| client.child_id()).flatten()
    }

    /// Returns the OS PID of the first live pooled session matching `language_id`.
    pub fn session_pid_for_language(&self, language_id: &str) -> Option<u32> {
        let entries: Vec<_> = {
            let state = lock_state(&self.state);
            state
                .entries
                .iter()
                .filter(|(k, _)| k.language_id == language_id)
                .map(|(_, v)| Arc::clone(v))
                .collect()
        };
        for entry in entries {
            if let Ok(mut guard) = entry.lock()
                && let Some(client) = guard.as_mut()
                && client.is_alive()
            {
                return client.child_id();
            }
        }
        None
    }

    /// Gracefully shuts down and reaps all pooled LSP child processes.
    pub fn shutdown_all(&self) {
        let entries: Vec<_> = {
            let mut state = lock_state(&self.state);
            state.last_used.clear();
            std::mem::take(&mut state.entries).into_values().collect()
        };
        for entry in entries {
            shutdown_entry(&entry);
        }
    }

    /// Executes a trusted diagnostics request using a warm session.
    pub fn execute_diagnostics(
        &self,
        config: &LspRequestConfig<'_>,
        params: &DiagnosticsParams,
    ) -> Result<ResponsePayload, DaemonError> {
        self.ensure_repo_root(config.repo_root)?;
        authorize_lsp(
            config,
            params.server.as_deref(),
            &params.server_args,
            params.allow_external_targets,
        )?;
        let limit = normalize_limit(params.limit)?;
        validate_diagnostics_params(params)?;
        let (rel_path, preset) = resolve_target_and_preset(
            params.path.as_deref(),
            params.language.as_deref(),
            params.workspace,
        )?;
        let source = if let Some(ref rel) = rel_path
            && !params.workspace
        {
            let max_bytes = LspLimits::default().max_message_bytes;
            Some(read_workspace_file(config.repo_root, rel, max_bytes)?)
        } else {
            None
        };
        let (key, trust) = resolve_trust_for_preset(
            preset,
            params.server.as_deref(),
            &params.server_args,
            config.repo_root,
        )?;
        let timeout = effective_lsp_timeout(params.timeout_ms, config.request_timeout);
        let result = self.with_session(
            &key,
            &trust,
            config.repo_root,
            timeout,
            params.allow_external_targets,
            |client| {
                run_diagnostics_op(client, rel_path.as_ref(), source.as_deref(), params, limit)
            },
        );
        let result = describe_outcome(result, None)?;
        Ok(ResponsePayload::Diagnostics { result })
    }

    fn with_session<T>(
        &self,
        key: &LspSessionKey,
        trust: &ServerTrust,
        repo_root: &Path,
        timeout: Duration,
        allow_external_targets: bool,
        op: impl FnOnce(&mut LiveLspClient) -> Result<T, LspLiveError>,
    ) -> Result<T, DaemonError> {
        self.ensure_repo_root(repo_root)?;
        let entry = self.acquire_entry(key);
        let mut guard = entry.lock().map_err(|_| DaemonError::ServerThread)?;
        if let Some(client) = guard.as_mut()
            && !client.is_alive()
        {
            *guard = None;
        }
        let reused = guard.is_some();
        if !reused {
            let mut lsp_cfg = LspClientConfig::new(key.language_id.clone());
            lsp_cfg.limits.request_timeout = timeout;
            lsp_cfg.allow_external_targets = allow_external_targets;
            let client = LiveLspClient::spawn(lsp_cfg, trust, repo_root)?;
            *guard = Some(client);
        }
        let Some(client) = guard.as_mut() else {
            return Err(DaemonError::ServerThread);
        };
        client.set_request_timeout(timeout);
        client.set_allow_external_targets(allow_external_targets);
        let result = if reused {
            client.reload_workspace_settings().and_then(|()| op(client))
        } else {
            op(client)
        };
        match result {
            Ok(value) => Ok(value),
            Err(err) => {
                if should_evict_session(&err) || !client.is_alive() {
                    *guard = None;
                }
                Err(DaemonError::Lsp(err))
            }
        }
    }

    fn acquire_entry(&self, key: &LspSessionKey) -> Arc<Mutex<Option<LiveLspClient>>> {
        let mut evicted = None;
        let entry = {
            let mut state = lock_state(&self.state);
            state.use_seq = state.use_seq.saturating_add(1);
            let seq = state.use_seq;
            if let Some(existing) = state.entries.get(key) {
                let arc = Arc::clone(existing);
                state.last_used.insert(key.clone(), seq);
                return arc;
            }
            if state.entries.len() >= MAX_LSP_SESSIONS {
                evicted = pop_eviction_candidate(&mut state);
            }
            let arc = Arc::new(Mutex::new(None));
            state.entries.insert(key.clone(), Arc::clone(&arc));
            state.last_used.insert(key.clone(), seq);
            arc
        };
        if let Some(evicted_arc) = evicted {
            shutdown_entry(&evicted_arc);
        }
        entry
    }
}

const fn should_evict_session(err: &LspLiveError) -> bool {
    matches!(
        err,
        LspLiveError::Timeout
            | LspLiveError::ServerExited
            | LspLiveError::ServerMissingComponent
            | LspLiveError::ServerMissingRuntime
            | LspLiveError::Protocol(_)
            | LspLiveError::Io(_)
            | LspLiveError::MessageTooLarge { .. }
            | LspLiveError::HeaderTooLarge
            | LspLiveError::TooManyHeaderLines
            | LspLiveError::TooManyNotifications { .. }
            | LspLiveError::Json(_)
    )
}

fn pop_eviction_candidate(state: &mut PoolState) -> Option<Arc<Mutex<Option<LiveLspClient>>>> {
    let dead_lru = state
        .last_used
        .iter()
        .filter(|(key, _)| {
            state
                .entries
                .get(*key)
                .is_some_and(|arc| arc.try_lock().is_ok_and(|g| g.is_none()))
        })
        .min_by_key(|(_, seq)| **seq)
        .map(|(key, _)| key.clone());
    let victim = dead_lru.or_else(|| {
        state
            .last_used
            .iter()
            .min_by_key(|(_, seq)| **seq)
            .map(|(key, _)| key.clone())
    })?;
    state.last_used.remove(&victim);
    state.entries.remove(&victim)
}

fn shutdown_entry(arc: &Mutex<Option<LiveLspClient>>) {
    let client = {
        let mut guard = lock_state(arc);
        guard.take()
    };
    if let Some(mut client) = client {
        client.set_request_timeout(POOL_SHUTDOWN_TIMEOUT);
        let _ = client.shutdown();
    }
}

fn lock_state<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn describe_outcome(
    result: Result<serde_json::Value, DaemonError>,
    operation: Option<crate::WireSemanticOperation>,
) -> Result<serde_json::Value, DaemonError> {
    match result {
        Err(DaemonError::Lsp(error)) => match error.reason() {
            Some(reason) => Ok(crate::unavailable_lsp_result(operation, reason)),
            None => Err(error.into()),
        },
        other => other,
    }
}
