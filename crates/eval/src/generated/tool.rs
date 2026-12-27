use super::{
    resolve::{self, Unavailable},
    setup::{self, Setup, Steps},
};
use crate::{
    EvalError,
    corpus::{
        Cache, Repository,
        cache::{ensure_directory, regular_or_missing},
    },
    process,
    scratch::Scratch,
};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const LOG_LIMIT: usize = 1024 * 1024;
const STEP_TIMEOUT: Duration = Duration::from_secs(20 * 60);

pub(super) struct Indexer {
    pub(super) name: &'static str,
    executable: PathBuf,
    composer: Option<PathBuf>,
    path: OsString,
}

impl Indexer {
    pub(super) fn discover(
        repo: &Repository,
        path: &OsStr,
        forbidden_roots: &[&Path],
        lookup: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, Unavailable> {
        let (name, executable) = resolve::indexer(&repo.language, path, forbidden_roots, lookup)?;
        let composer = if name == "scip-php" {
            Some(process::executable(path, "composer").ok_or(Unavailable::Missing("composer"))?)
        } else {
            None
        };
        Ok(Self {
            name,
            executable,
            composer,
            path: path.to_owned(),
        })
    }

    fn command(&self, program: &Path, work: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(work)
            .env_clear()
            .env("PATH", &self.path);
        if !self.isolated() {
            command.envs(inherited_environment(self.name, |name| {
                std::env::var_os(name)
            }));
        }
        command
    }

    fn isolated(&self) -> bool {
        matches!(self.name, "scip-typescript" | "scip-python" | "scip-go")
    }

    fn version(&self, work: &Path, scratch_parent: &Path) -> Result<String, EvalError> {
        if self.composer.is_some() {
            // scip-php prints usage for unknown flags; the SCIP metadata version is used instead.
            return Ok("unknown".into());
        }
        let scratch = self
            .isolated()
            .then(|| Scratch::create_in(scratch_parent))
            .transpose()?;
        let mut command = self.command(&self.executable, work);
        if let Some(scratch) = &scratch {
            let home = scratch.path();
            setup::minimal_environment(command.current_dir(home), &self.path, home);
        }
        let result = process::capture(command.arg("--version"), Duration::from_secs(10), 4096);
        Ok(result
            .ok()
            .filter(|(status, _)| status.success())
            .and_then(|(_, bytes)| String::from_utf8(bytes).ok())
            .and_then(|text| {
                text.lines()
                    .find(|line| !line.trim().is_empty())
                    .map(|line| {
                        let line = line.trim();
                        line.strip_prefix(self.name)
                            .map_or(line, str::trim)
                            .to_owned()
                    })
            })
            .unwrap_or_else(|| "unknown".into()))
    }

    pub(super) fn index(
        &self,
        cache: &Cache,
        repo: &Repository,
        work: &Path,
        scip: &Path,
    ) -> Result<(String, Option<Setup>), EvalError> {
        let log_path = cache.file("logs", &format!("{}-truth.log", repo.id))?;
        let log_parent = log_path
            .parent()
            .ok_or_else(|| EvalError::Invalid("invalid log destination".into()))?;
        let scratch = Scratch::create_in(log_parent)?;
        let pending = scratch.path().join("truth.log");
        let mut log = create_private_file(&pending)?;
        let version = self.version(work, log_parent)?;
        let result = self.steps(cache, repo, work, scip, &mut log);
        regular_or_missing(&log_path)?;
        fs::rename(pending, log_path)?;
        Ok((version, result?))
    }

    fn steps(
        &self,
        cache: &Cache,
        repo: &Repository,
        work: &Path,
        scip: &Path,
        log: &mut File,
    ) -> Result<Option<Setup>, EvalError> {
        let mut remaining = LOG_LIMIT;
        let mut run = |command: &mut Command, name| {
            let status = process::capture_stderr(command, STEP_TIMEOUT, &mut remaining, log)?;
            if !status.success() {
                return Err(EvalError::Invalid(format!(
                    "{name} failed ({status}); see truth log"
                )));
            }
            Ok(())
        };
        if let Some(composer) = &self.composer {
            super::composer::prepare(work)?;
            run(&mut self.composer_install(composer, work), "composer")?;
        }
        let mut index = self.indexer_command(cache, repo, work, scip)?;
        let setup = if self.isolated() {
            let steps = Steps::new(cache, repo)?;
            let setup = setup::prepare(cache, repo, work, &self.path, &steps, &mut index)?;
            setup::run_to_index_file(&mut index, scip, self.name, &mut run)?;
            setup
        } else {
            run(&mut index, self.name)?;
            None
        };
        if self.composer.is_some() {
            move_php_output(work, scip)?;
        }
        Ok(setup)
    }

    fn composer_install(&self, composer: &Path, work: &Path) -> Command {
        let mut command = self.command(composer, work);
        command.args([
            "install",
            "--no-dev",
            "--ignore-platform-reqs",
            "--no-interaction",
            "--no-scripts",
            "--no-plugins",
            "--prefer-dist",
        ]);
        command
    }

    fn indexer_command(
        &self,
        cache: &Cache,
        repo: &Repository,
        work: &Path,
        scip: &Path,
    ) -> Result<Command, EvalError> {
        let mut command = self.command(&self.executable, work);
        match self.name {
            "rust-analyzer" => {
                let target = cache.directory_entry("target", repo)?;
                ensure_directory(&target)?;
                command
                    .arg("scip")
                    .arg(work)
                    .arg("--output")
                    .arg(scip)
                    .env("CARGO_TARGET_DIR", target);
            }
            "scip-dotnet" => {
                command
                    .arg("index")
                    .arg("--working-directory")
                    .arg(work)
                    .arg("--output")
                    .arg(scip);
            }
            _ => {}
        }
        Ok(command)
    }
}

fn move_php_output(work: &Path, scip: &Path) -> Result<(), EvalError> {
    let php_output = work.join("index.scip");
    if !regular_or_missing(&php_output)? {
        return Err(EvalError::Invalid(
            "scip-php did not produce index.scip".into(),
        ));
    }
    fs::rename(php_output, scip)?;
    Ok(())
}

// These build-oriented tools use the user's installed SDK and dependency caches:
// rustup/Cargo, .NET/NuGet and Composer each resolve their own HOME-based configuration.
fn inherited_environment(
    tool: &str,
    lookup: impl Fn(&str) -> Option<OsString>,
) -> Vec<(&'static str, OsString)> {
    let tool_variables: &[_] = match tool {
        "rust-analyzer" => &["CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN"],
        "scip-dotnet" => &[
            "DOTNET_ROOT",
            "DOTNET_CLI_TELEMETRY_OPTOUT",
            "DOTNET_NOLOGO",
            "NUGET_PACKAGES",
        ],
        "scip-php" => &[
            "COMPOSER_HOME",
            "COMPOSER_CACHE_DIR",
            "XDG_CACHE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
        ],
        _ => return Vec::new(),
    };
    ["HOME", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE"]
        .iter()
        .chain(tool_variables)
        .filter_map(|name| lookup(name).map(|value| (*name, value)))
        .collect()
}

fn create_private_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
