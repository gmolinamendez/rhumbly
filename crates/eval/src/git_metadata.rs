//! Read-only Git metadata without enabling repository-configured status filters.
use crate::{environment::probe, process, scratch::Scratch};
use rhumbly_core::simplified;
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read},
    path::Path,
    process::Command,
};

struct GitPaths<'a> {
    worktree: &'a Path,
    index: &'a Path,
    objects: &'a Path,
    exclude: &'a Path,
    sha: &'a str,
}

pub(crate) fn read(root: &Path, path: &OsStr) -> (Option<String>, Option<bool>) {
    let Some(executable) = process::executable(path, if cfg!(windows) { "git.exe" } else { "git" })
    else {
        return (None, None);
    };
    let paths = probe(git(&executable).current_dir(simplified(root)).args([
        "rev-parse",
        "--path-format=absolute",
        "--show-toplevel",
        "--git-path",
        "index",
        "--git-path",
        "objects",
        "--git-path",
        "info/exclude",
        "HEAD",
    ]));
    let Some(paths) = paths.as_deref().and_then(GitPaths::parse) else {
        return (None, None);
    };
    // Git prints the drive form of the root.
    if paths.worktree != simplified(root) {
        return (None, None);
    }
    let dirty = dirty(&executable, &paths);
    (Some(paths.sha.into()), dirty)
}

impl<'a> GitPaths<'a> {
    fn parse(output: &'a str) -> Option<Self> {
        let mut lines = output.lines();
        let paths = Self {
            worktree: absolute(lines.next()?)?,
            index: absolute(lines.next()?)?,
            objects: absolute(lines.next()?)?,
            exclude: absolute(lines.next()?)?,
            sha: lines.next()?,
        };
        (lines.next().is_none()
            && matches!(paths.sha.len(), 40 | 64)
            && paths.sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(paths)
    }
}

fn absolute(path: &str) -> Option<&Path> {
    let path = Path::new(path);
    path.is_absolute().then_some(path)
}

fn dirty(executable: &Path, paths: &GitPaths<'_>) -> Option<bool> {
    let scratch = Scratch::create().ok()?;
    let directory = scratch.path();
    // Borrow the original objects and index. Use a detached HEAD and fresh config so
    // worktree attributes cannot select a repository-configured executable filter.
    fs::write(directory.join("HEAD"), format!("{}\n", paths.sha)).ok()?;
    fs::create_dir(directory.join("refs")).ok()?;
    if paths.sha.len() == 64 {
        fs::write(
            directory.join("config"),
            "[core]\nrepositoryformatversion=1\n[extensions]\nobjectFormat=sha256\n",
        )
        .ok()?;
    }
    copy_exclude(paths.exclude, directory).ok()?;
    let output = probe(
        git(executable)
            .current_dir(simplified(paths.worktree))
            .env("GIT_DIR", simplified(directory))
            .env("GIT_INDEX_FILE", simplified(paths.index))
            .env("GIT_OBJECT_DIRECTORY", simplified(paths.objects))
            .env("GIT_WORK_TREE", simplified(paths.worktree))
            .args([
                "status",
                "--porcelain=v1",
                "--untracked-files=normal",
                "--ignore-submodules=all",
            ]),
    )?;
    Some(!output.is_empty())
}

fn copy_exclude(source: &Path, directory: &Path) -> io::Result<()> {
    const LIMIT: usize = 256 * 1024;
    match source.symlink_metadata() {
        Ok(metadata) if metadata.is_file() && metadata.len() <= LIMIT as u64 => {}
        Ok(_) => return Err(io::Error::other("unsupported Git exclude file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    }
    let mut contents = Vec::new();
    File::open(source)?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut contents)?;
    if contents.len() > LIMIT {
        return Err(io::Error::other("Git exclude file exceeds its size limit"));
    }
    let info = directory.join("info");
    fs::create_dir(&info)?;
    fs::write(info.join("exclude"), contents)
}

fn git(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .env_clear()
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "--no-pager",
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
        ]);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_revision_of_a_canonical_root() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        for args in [
            &["init", "--quiet"][..],
            &["commit", "--allow-empty", "--quiet", "-m", "one"][..],
        ] {
            let status = std::process::Command::new("git")
                .current_dir(simplified(&root))
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(["-c", "commit.gpgSign=false"])
                .args(args)
                .status()?;
            assert!(status.success());
        }
        let path = std::env::var_os("PATH").ok_or("PATH is not set")?;
        let (revision, dirty) = read(&root, &path);
        assert_eq!(revision.map(|revision| revision.len()), Some(40));
        assert_eq!(dirty, Some(false));
        Ok(())
    }
}
