//! `rhumbly update`: reinstalls the CLI from the public repository with cargo.

mod aside;
#[cfg(test)]
mod tests;

use crate::output::{Output, escaped};
use anyhow::Context as _;
use aside::Aside;
use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
};

const REPOSITORY: &str = "https://github.com/pacheco20222/rhumbly";
const CARGO_ARGUMENTS: [&str; 7] = [
    "install",
    "--locked",
    "--git",
    REPOSITORY,
    "--branch",
    "main",
    "rhumbly-cli",
];
/// Windows cannot overwrite the executable of a running process.
const MOVES_RUNNING_BINARY: bool = cfg!(windows);

pub(crate) fn run(output: &mut Output<impl Write>) -> anyhow::Result<()> {
    let executable = std::env::current_exe().context("locate the running rhumbly binary")?;
    eprintln!("update: building the latest main of {REPOSITORY} (uses the network)");
    install(&executable, MOVES_RUNNING_BINARY, |cargo| {
        cargo.status().map(|status| status.success())
    })?;
    if MOVES_RUNNING_BINARY {
        eprintln!("update: restart running `rhumbly` servers and watchers to use the new version");
    }
    output.emit(
        "rhumbly.update.v1",
        serde_json::json!({"repository": REPOSITORY, "branch": "main"}),
        format_args!(
            "cargo's bin directory has the latest {} main; check `rhumbly --version`",
            escaped(REPOSITORY)
        ),
    )
}

/// Runs cargo through `run_cargo`, which returns whether the command succeeded.
fn install(
    executable: &Path,
    moves_running_binary: bool,
    run_cargo: impl FnOnce(&mut Command) -> io::Result<bool>,
) -> anyhow::Result<()> {
    let aside = if moves_running_binary {
        aside::remove_leftovers(executable);
        let aside = Aside::create(executable)
            .with_context(|| format!("move the running binary {executable:?} aside"))?;
        Some(aside)
    } else {
        None
    };
    let failure = match run_cargo(&mut cargo_command(executable)) {
        Ok(true) => return Ok(()),
        Ok(false) => anyhow::anyhow!("cargo install failed; rhumbly was not updated"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            anyhow::anyhow!("cargo was not found on PATH; install Rust from https://rustup.rs")
        }
        Err(error) => anyhow::Error::new(error).context("run cargo"),
    };
    // A restore can fail while a process runs the copy. The copy is the same binary, so only a
    // missing executable is worth reporting.
    if let Some(aside) = aside
        && let Err(error) = aside.restore()
        && !executable.exists()
    {
        return Err(failure.context(error));
    }
    Err(failure)
}

fn cargo_command(executable: &Path) -> Command {
    let mut cargo = Command::new("cargo");
    cargo
        .args(CARGO_ARGUMENTS)
        .stdin(Stdio::null())
        // stdout carries results only.
        .stdout(Stdio::from(io::stderr()));
    // Keeps rustup from reading a `rust-toolchain.toml` of the repository the user is in.
    if let Some(directory) = executable.parent() {
        cargo.current_dir(directory);
    }
    cargo
}
