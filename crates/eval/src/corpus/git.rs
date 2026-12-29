//! Git operations for a local SHA-1 cache. Configuration isolation uses Unix /dev/null.
use super::cache::directory_exists;
use crate::{
    EvalError,
    process::{capture, executable, restricted_path},
};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

pub(crate) const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
const OUTPUT_LIMIT: usize = 1024 * 1024;

pub(crate) struct Git {
    executable: PathBuf,
    path: OsString,
    #[cfg(test)]
    file_protocol: bool,
}

impl Git {
    pub(crate) fn discover() -> Result<Self, EvalError> {
        if !cfg!(unix) {
            return Err(EvalError::Unsupported);
        }
        let path = restricted_path(&std::env::var_os("PATH").unwrap_or_default())?;
        let executable =
            executable(&path, "git").ok_or_else(|| EvalError::Invalid("git not found".into()))?;
        Ok(Self {
            executable,
            path,
            #[cfg(test)]
            file_protocol: false,
        })
    }

    #[cfg(all(test, unix))]
    pub(crate) fn file_for_tests() -> Result<Self, EvalError> {
        Ok(Self {
            file_protocol: true,
            ..Self::discover()?
        })
    }

    fn command(&self, directory: Option<&Path>) -> Command {
        let mut command = Command::new(&self.executable);
        // Git environment overrides can redirect repository, config, and helper discovery.
        for (key, _) in std::env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"GIT_") {
                command.env_remove(key);
            }
        }
        command
            .args(["--no-pager", "--no-optional-locks"])
            .env("PATH", &self.path)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.attributesFile=/dev/null",
                "-c",
                "core.symlinks=false",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "protocol.allow=never",
                "-c",
                "protocol.https.allow=always",
                "-c",
                "submodule.recurse=false",
            ]);
        #[cfg(test)]
        if self.file_protocol {
            command.args(["-c", "protocol.file.allow=always"]);
        }
        if let Some(directory) = directory {
            command.arg("-C").arg(rhumbly_core::simplified(directory));
        }
        command
    }

    pub(crate) fn run(
        &self,
        directory: Option<&Path>,
        args: impl IntoIterator<Item = impl AsRef<OsStr>>,
        operation: &str,
        timeout: Duration,
    ) -> Result<Vec<u8>, EvalError> {
        let (status, stdout) = capture(self.command(directory).args(args), timeout, OUTPUT_LIMIT)?;
        if !status.success() {
            return Err(EvalError::Invalid(format!(
                "git {operation} failed ({status})"
            )));
        }
        Ok(stdout)
    }

    pub(crate) fn verify_checkout(&self, dir: &Path, sha: &str) -> Result<(), EvalError> {
        if !directory_exists(dir)? || !directory_exists(&dir.join(".git"))? {
            return Err(EvalError::Invalid(
                "missing checkout or Git directory".into(),
            ));
        }
        let run = |args, operation| self.run(Some(dir), args, operation, LOCAL_TIMEOUT);
        let head = run(["rev-parse", "HEAD"], "rev-parse HEAD")?;
        if head.strip_suffix(b"\n") != Some(sha.as_bytes()) {
            return Err(EvalError::Invalid(format!(
                "checkout HEAD does not match pin {sha}"
            )));
        }
        let status = self.run(
            Some(dir),
            ["status", "--porcelain", "--untracked-files=all"],
            "status",
            LOCAL_TIMEOUT,
        )?;
        if !status.is_empty() {
            return Err(EvalError::Invalid("checkout is dirty".into()));
        }
        Ok(())
    }
}
