//! Explicit trust gate and isolated process builder for live language servers.

use crate::lsp_live::{LspLiveError, preset::resolve_program};
use rhumbly_core::simplified;
use std::{
    env,
    ffi::OsStr,
    path::Path,
    process::{Command, Stdio},
};

const FORBIDDEN_SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "csh",
    "tcsh",
    "ash",
    "fish",
    "nu",
    "cmd",
    "powershell",
    "pwsh",
];

const FORBIDDEN_ENV_VARS: &[&str] = &[
    "NODE_OPTIONS",
    "PYTHONSTARTUP",
    "PYTHONPATH",
    "PERL5OPT",
    "RUBYOPT",
    "BASH_ENV",
    "ENV",
    "RUSTC_WRAPPER",
];

/// Explicit approval required before launching any external language server process.
///
/// Defaults to [`ServerTrust::Untrusted`], which refuses process execution.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ServerTrust {
    /// Server execution is forbidden.
    #[default]
    Untrusted,
    /// Caller explicitly approved the executable, arguments, and environment allowlist.
    ExplicitlyApproved {
        /// Direct executable path or program name (never executed through a shell).
        command: String,
        /// Exact argument vector passed directly to `Command::args`.
        args: Vec<String>,
        /// Environment variable names inherited from the parent process after `env_clear()`.
        allowlisted_env: Vec<String>,
    },
}

/// Validates trust and builds an isolated [`Command`] with `env_clear()` and no shell.
pub fn build_command(trust: &ServerTrust, canonical_root: &Path) -> Result<Command, LspLiveError> {
    let ServerTrust::ExplicitlyApproved {
        command,
        args,
        allowlisted_env,
    } = trust
    else {
        return Err(LspLiveError::UntrustedServer);
    };

    for arg in args {
        if arg.contains('\0') {
            return Err(LspLiveError::InvalidArg);
        }
    }
    for name in allowlisted_env {
        validate_env_name(name)?;
    }

    let resolved = resolve_program(Path::new(command), canonical_root)?;
    let proxy = rhumbly_workspace::rustup::is_proxy(
        resolved
            .arg0
            .as_deref()
            .and_then(|name| name.to_str())
            .unwrap_or_default(),
        &resolved.executable,
    );
    let mut cmd = Command::new(simplified(&resolved.executable));
    #[cfg(unix)]
    if let Some(arg0) = &resolved.arg0 {
        use std::os::unix::process::CommandExt;
        cmd.arg0(arg0);
    }
    cmd.args(args)
        .current_dir(simplified(canonical_root))
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for name in allowlisted_env {
        if let Some(value) = env::var_os(name) {
            cmd.env(name, value);
        }
    }
    let rust_analyzer = proxy
        || resolved.executable.file_stem() == Some(OsStr::new("rust-analyzer"))
        || resolved
            .arg0
            .as_deref()
            .and_then(|name| Path::new(name).file_stem())
            == Some(OsStr::new("rust-analyzer"));
    if rust_analyzer {
        // rust-analyzer runs `cargo`/`rustc`, which may be rustup proxies on PATH even
        // when the server itself is not; pin the toolchain either way.
        configure_rustup(&mut cmd, canonical_root, proxy)?;
    }
    Ok(cmd)
}

/// Refuses repository toolchain files that select a path and pins the validated
/// channel. A rustup-proxied server needs a channel; another rust-analyzer only
/// gets one pinned when rustup has one to offer.
fn configure_rustup(
    cmd: &mut Command,
    root: &Path,
    require_channel: bool,
) -> Result<(), LspLiveError> {
    use rhumbly_workspace::rustup;
    let selected = rustup::repository_toolchain(root).map_err(LspLiveError::InvalidToolchain)?;
    let env_path = |key| {
        cmd.get_envs()
            .find_map(|(name, value)| (name == key).then_some(value).flatten())
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let home =
        env_path("RUSTUP_HOME").or_else(|| env_path("HOME").map(|home| home.join(".rustup")));
    let home = home.and_then(|path| path.canonicalize().ok());
    if home.as_ref().is_some_and(|home| home.starts_with(root)) {
        return Err(LspLiveError::InvalidToolchain(
            "rustup home must be outside the workspace".into(),
        ));
    }
    let channel = selected.or_else(|| home.as_deref().and_then(rustup::default_toolchain));
    if channel.is_none() && require_channel {
        return Err(LspLiveError::InvalidToolchain(
            "no default toolchain in rustup settings".into(),
        ));
    }
    if let Some(home) = home {
        cmd.env("RUSTUP_HOME", simplified(&home));
    } else {
        cmd.env_remove("RUSTUP_HOME");
    }
    if let Some(channel) = channel {
        cmd.env("RUSTUP_TOOLCHAIN", channel);
    }
    cmd.env("RUSTUP_AUTO_INSTALL", "0");
    Ok(())
}

pub(super) fn validate_executable(command: &Path) -> Result<(), LspLiveError> {
    let Some(file_name) = command.file_name().and_then(|name| name.to_str()) else {
        return Err(LspLiveError::InvalidExecutable(
            "executable path must have a valid file name",
        ));
    };
    let lower = file_name.to_ascii_lowercase();
    #[cfg(windows)]
    if lower.ends_with(".bat") || lower.ends_with(".cmd") {
        return Err(LspLiveError::InvalidExecutable(
            "shell scripts are forbidden",
        ));
    }
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    if FORBIDDEN_SHELLS.contains(&stem) {
        return Err(LspLiveError::InvalidExecutable(
            "shell executables are forbidden",
        ));
    }
    Ok(())
}

fn validate_env_name(name: &str) -> Result<(), LspLiveError> {
    if name.is_empty() || name.contains('\0') || name.contains('=') {
        return Err(LspLiveError::InvalidEnv);
    }
    let upper = name.to_ascii_uppercase();
    if upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
        || FORBIDDEN_ENV_VARS.contains(&upper.as_str())
    {
        return Err(LspLiveError::InvalidEnv);
    }
    Ok(())
}
