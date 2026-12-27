use anyhow::{Context, Result, ensure};
use assert_cmd::Command;
use serde_json::Value;
use std::{env, fs, path::Path, process::Output, time::Duration};

pub(super) fn same_executable(left: &Path, right: &Path) -> bool {
    if let (Ok(left), Ok(right)) = (left.canonicalize(), right.canonicalize())
        && left == right
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(left), Ok(right)) = (left.metadata(), right.metadata()) {
            return (left.dev(), left.ino()) == (right.dev(), right.ino());
        }
    }
    false
}

pub(super) fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    metadata.is_file()
}

pub(super) fn rhumbly(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command
        .args(["--repo"])
        .arg(root)
        .args(["--format", "json"])
        .current_dir(root)
        .timeout(Duration::from_secs(25));
    command
}

pub(super) fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name() == "expected.toml" {
            continue;
        }
        let file_type = entry.file_type()?;
        let target = to.join(entry.file_name());
        if file_type.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            ensure!(file_type.is_file(), "fixture entry must be a regular file");
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub(super) fn init_git(root: &Path) -> Result<()> {
    for args in [
        &["init", "--template=", "-q"][..],
        &["add", "--", "."][..],
        &[
            "-c",
            "user.name=Rhumbly Parity",
            "-c",
            "user.email=parity@example.invalid",
            "commit",
            "--no-gpg-sign",
            "-qm",
            "Parity fixture",
        ][..],
    ] {
        let mut command = Command::new("git");
        command
            .current_dir(root)
            .env_clear()
            .env("PATH", env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
            .args(args)
            .timeout(Duration::from_secs(5));
        let output = command.output()?;
        ensure!(
            output.status.success(),
            "fixture git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

pub(crate) fn json(output: &Output) -> Result<Value> {
    ensure!(output.status.success(), "Rhumbly exited unsuccessfully");
    serde_json::from_slice(&output.stdout).context("Rhumbly did not return a JSON report")
}
