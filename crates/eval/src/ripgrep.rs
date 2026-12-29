//! Lexical development baseline using the real ripgrep JSON interface.
use crate::{Budget, Kind, Output, Query, RunFailure, Support, Tool, pack, process};
use rhumbly_context::{TermKind, extract_terms};
use std::{
    collections::BTreeSet,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const MAX_RG_OUTPUT: usize = 32 * 1024 * 1024;
mod windows;

enum State {
    Missing,
    Broken(RunFailure),
    Ready {
        executable: PathBuf,
        version: String,
    },
}

/// A lexical runner over a local fixture.
pub struct Ripgrep {
    root: PathBuf,
    path: OsString,
    state: State,
    corpus: bool,
}

impl Ripgrep {
    /// Searches the supplied PATH and checks the executable's reported version.
    pub fn discover(root: &Path, path: &OsStr) -> Self {
        let executable = process::executable(path, if cfg!(windows) { "rg.exe" } else { "rg" });
        Self::from_executable(root, path, executable)
    }

    pub(crate) fn at(
        root: &Path,
        path: &OsStr,
        executable: &Path,
    ) -> Result<Self, crate::EvalError> {
        if !process::is_executable(executable) {
            return Err(crate::EvalError::Invalid(
                "--rg-path must be an absolute path to an executable regular file".into(),
            ));
        }
        Ok(Self::from_executable(
            root,
            path,
            Some(executable.to_owned()),
        ))
    }

    fn from_executable(root: &Path, path: &OsStr, executable: Option<PathBuf>) -> Self {
        let (path, state) = match process::restricted_path(path) {
            Ok(path) => {
                let state = executable.map_or(State::Missing, |executable| {
                    match version(&executable, &path) {
                        Ok(version) => State::Ready {
                            executable,
                            version,
                        },
                        Err(failure) => State::Broken(failure),
                    }
                });
                (path, state)
            }
            Err(failure) => (OsString::new(), State::Broken(failure)),
        };
        Self {
            root: root.canonicalize().unwrap_or_else(|_| root.to_owned()),
            path,
            state,
            corpus: false,
        }
    }

    pub(crate) fn set_root(&mut self, root: &Path) {
        self.root = root.to_owned();
    }

    pub(crate) fn enable_corpus(&mut self) {
        self.corpus = true;
    }

    fn search(
        &self,
        executable: &Path,
        query: &Query,
        budget: Budget,
    ) -> Result<Output, RunFailure> {
        let start = Instant::now();
        let patterns = if self.corpus && query.kind == Kind::Definition {
            query
                .target()
                .rsplit('.')
                .next()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .into_iter()
                .collect()
        } else {
            identifier_patterns(&query.task)
        };
        if patterns.is_empty() {
            return Ok(pack([], budget));
        }
        let mut command = rg_command(executable, &self.path);
        configure_search(&mut command, &self.root, &patterns, self.corpus);
        let remaining = budget.timeout.saturating_sub(start.elapsed());
        let (status, bytes) = process::capture(&mut command, remaining, MAX_RG_OUTPUT)?;
        if !matches!(status.code(), Some(0 | 1)) {
            return Err(failed_status(status));
        }
        let spans = windows::windows(&self.root, &bytes, start, budget.timeout)?;
        let output = pack(spans, budget);
        if start.elapsed() >= budget.timeout {
            return Err(RunFailure::Timeout);
        }
        Ok(output)
    }
}

impl Tool for Ripgrep {
    fn name(&self) -> &'static str {
        "ripgrep"
    }

    fn version(&self) -> Option<&str> {
        match &self.state {
            State::Ready { version, .. } => Some(version),
            _ => None,
        }
    }

    fn supports(&self, kind: Kind) -> Support {
        if matches!(self.state, State::Missing) {
            return Support::Unsupported("rg is absent from PATH");
        }
        match kind {
            Kind::Context => Support::Supported,
            Kind::Definition if self.corpus => Support::Supported,
            Kind::CallSites => Support::Unsupported("call-site resolution is structural"),
            _ => Support::Unsupported(
                "lexical windows do not identify definitions or caller symbols",
            ),
        }
    }

    fn run(&self, query: &Query, budget: Budget) -> Result<Output, RunFailure> {
        match &self.state {
            State::Ready { executable, .. } => self.search(executable, query, budget),
            State::Missing => Err(RunFailure::Error("rg is absent from PATH".into())),
            State::Broken(failure) => Err(match failure {
                RunFailure::Timeout => RunFailure::Timeout,
                RunFailure::Crash(message) => RunFailure::Crash(message.clone()),
                RunFailure::Error(message) => RunFailure::Error(message.clone()),
            }),
        }
    }
}

fn rg_command(executable: &Path, path: &OsStr) -> Command {
    let mut command = Command::new(executable);
    command.env_clear().env("LANG", "C").env("LC_ALL", "C");
    if !path.is_empty() {
        command.env("PATH", path);
    }
    command
}

fn version(executable: &Path, path: &OsStr) -> Result<String, RunFailure> {
    let (status, bytes) = process::capture(
        rg_command(executable, path).arg("--version"),
        Duration::from_secs(2),
        4096,
    )?;
    if !status.success() {
        return Err(failed_status(status));
    }
    let text = String::from_utf8(bytes).map_err(|error| RunFailure::Error(error.to_string()))?;
    if !text.starts_with("ripgrep ") {
        return Err(RunFailure::Error(
            "rg did not identify itself as ripgrep".into(),
        ));
    }
    Ok(text.trim_end().to_owned())
}

fn failed_status(status: std::process::ExitStatus) -> RunFailure {
    let message = format!("ripgrep exited with {status}");
    if matches!(status.code(), Some(1 | 2)) {
        RunFailure::Error(message)
    } else {
        RunFailure::Crash(message)
    }
}

fn identifier_patterns(task: &str) -> BTreeSet<String> {
    let mut patterns = BTreeSet::new();
    for term in extract_terms(task).terms {
        match term.kind {
            TermKind::Identifier => {
                patterns.insert(term.text);
            }
            TermKind::Qualified => patterns.extend(term.dotted().split('.').map(str::to_owned)),
            _ => {}
        }
    }
    patterns
}

fn configure_search(command: &mut Command, root: &Path, patterns: &BTreeSet<String>, corpus: bool) {
    command.current_dir(rhumbly_core::simplified(root)).args([
        "--no-config",
        "--fixed-strings",
        "--json",
        "--sort",
        "path",
    ]);
    if !corpus {
        command.arg("--no-ignore");
    }
    for pattern in patterns {
        command.args(["-e", pattern]);
    }
    command.args(["--", "."]);
}
