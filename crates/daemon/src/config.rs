use crate::DaemonError;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

/// Default maximum framed JSONL message size (1 MiB).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 1024 * 1024;
/// Hard ceiling for configured frame size (16 MiB).
pub const HARD_MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// Default maximum concurrent active requests.
pub const DEFAULT_MAX_CONCURRENT_REQUESTS: usize = 4;
/// Hard ceiling for concurrent active requests.
pub const HARD_MAX_CONCURRENT_REQUESTS: usize = 16;
/// Default per-request execution timeout.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LSP_TIMEOUT: Duration = Duration::from_secs(60);

/// Default daemon idle shutdown timeout.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Configuration for [`crate::DaemonServer`].
#[derive(Debug, Clone)]
pub struct DaemonConfig {
    /// Repository root pinned for the daemon's lifetime.
    pub repo_root: PathBuf,
    /// Socket path (Unix) or loopback address file (non-Unix).
    pub socket_path: PathBuf,
    /// Optional path to write the `0600` session token file.
    pub token_path: Option<PathBuf>,
    /// Maximum concurrent in-flight requests (1..=[`HARD_MAX_CONCURRENT_REQUESTS`]).
    pub max_concurrent_requests: usize,
    /// Maximum JSONL frame size in bytes (1..=[`HARD_MAX_FRAME_BYTES`]).
    pub max_frame_bytes: usize,
    /// Maximum wall-clock duration allocated to a single request.
    pub request_timeout: Duration,
    /// Maximum idle period with zero active requests before exiting.
    pub idle_timeout: Duration,
    /// Permit trusted semantic and diagnostics requests to spawn external language servers.
    pub trust_lsp: bool,
    /// Permit semantic and diagnostics requests to override preset server binaries or args.
    pub allow_lsp_server_override: bool,
    /// Permit semantic and diagnostics requests to ground regular files outside the workspace read-only.
    pub allow_external_targets: bool,
}

impl DaemonConfig {
    /// Creates a configuration with safe defaults for `repo_root` and `socket_path`.
    pub fn new(repo_root: impl Into<PathBuf>, socket_path: impl Into<PathBuf>) -> Self {
        Self {
            repo_root: repo_root.into(),
            socket_path: socket_path.into(),
            token_path: None,
            max_concurrent_requests: DEFAULT_MAX_CONCURRENT_REQUESTS,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            trust_lsp: false,
            allow_lsp_server_override: false,
            allow_external_targets: false,
        }
    }

    pub(crate) fn validate(&self) -> Result<ValidatedConfig, DaemonError> {
        if !(1..=HARD_MAX_CONCURRENT_REQUESTS).contains(&self.max_concurrent_requests) {
            return Err(DaemonError::Config(format!(
                "max_concurrent_requests must be between 1 and {HARD_MAX_CONCURRENT_REQUESTS}"
            )));
        }
        if !(256..=HARD_MAX_FRAME_BYTES).contains(&self.max_frame_bytes) {
            return Err(DaemonError::Config(format!(
                "max_frame_bytes must be between 256 and {HARD_MAX_FRAME_BYTES}"
            )));
        }
        if self.request_timeout.is_zero() {
            return Err(DaemonError::Config(
                "request_timeout must be greater than zero".to_owned(),
            ));
        }
        if self.idle_timeout.is_zero() {
            return Err(DaemonError::Config(
                "idle_timeout must be greater than zero".to_owned(),
            ));
        }
        let repo_root = validate_repo_root(&self.repo_root)?;
        Ok(ValidatedConfig {
            repo_root,
            socket_path: self.socket_path.clone(),
            token_path: self.token_path.clone(),
            max_concurrent_requests: self.max_concurrent_requests,
            max_frame_bytes: self.max_frame_bytes,
            request_timeout: self.request_timeout,
            idle_timeout: self.idle_timeout,
            trust_lsp: self.trust_lsp,
            allow_lsp_server_override: self.allow_lsp_server_override,
            allow_external_targets: self.allow_external_targets,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ValidatedConfig {
    pub(crate) repo_root: PathBuf,
    pub(crate) socket_path: PathBuf,
    pub(crate) token_path: Option<PathBuf>,
    pub(crate) max_concurrent_requests: usize,
    pub(crate) max_frame_bytes: usize,
    pub(crate) request_timeout: Duration,
    pub(crate) idle_timeout: Duration,
    pub(crate) trust_lsp: bool,
    pub(crate) allow_lsp_server_override: bool,
    pub(crate) allow_external_targets: bool,
}

impl ValidatedConfig {
    pub(crate) fn lsp(&self) -> crate::LspRequestConfig<'_> {
        crate::LspRequestConfig {
            repo_root: &self.repo_root,
            request_timeout: self.request_timeout.min(MAX_LSP_TIMEOUT),
            trust_lsp: self.trust_lsp,
            allow_lsp_server_override: self.allow_lsp_server_override,
            allow_external_targets: self.allow_external_targets,
        }
    }
}

fn validate_repo_root(path: &Path) -> Result<PathBuf, DaemonError> {
    let meta = fs::symlink_metadata(path).map_err(|source| DaemonError::io(path, source))?;
    if meta.file_type().is_symlink() {
        return Err(DaemonError::unsafe_path(
            path,
            "repo_root must not be a symlink",
        ));
    }
    if !meta.is_dir() {
        return Err(DaemonError::Config(format!(
            "repo_root {path:?} is not a directory"
        )));
    }
    let canonical = fs::canonicalize(path).map_err(|source| DaemonError::io(path, source))?;
    let workspace = rhumbly_workspace::discover(&canonical)?;
    if workspace.root != canonical {
        return Err(DaemonError::Config(format!(
            "repo_root {:?} must match workspace root {:?}",
            canonical, workspace.root
        )));
    }
    Ok(workspace.root)
}
