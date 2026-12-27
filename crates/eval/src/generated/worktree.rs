use crate::{
    EvalError,
    corpus::{
        Cache, Repository,
        cache::directory_exists,
        git::{Git, LOCAL_TIMEOUT},
    },
};
use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

pub(super) struct Worktree<'a> {
    git: &'a Git,
    checkout: &'a Path,
    path: PathBuf,
    _lock: File,
}

impl<'a> Worktree<'a> {
    pub(super) fn prepare(
        git: &'a Git,
        cache: &Cache,
        repo: &Repository,
        checkout: &'a Path,
    ) -> Result<Self, EvalError> {
        let path = cache.directory_entry("work", repo)?;
        let lock_path = cache.file("work", &format!("{}.lock", repo.id))?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_path)?;
        lock.try_lock().map_err(io::Error::from)?;
        let worktree = Self {
            git,
            checkout,
            path,
            _lock: lock,
        };
        // A registered worktree whose directory vanished would otherwise wedge every later build.
        worktree.prune()?;
        if worktree.registered()? {
            worktree.remove()?;
            worktree.prune()?;
        }
        if directory_exists(worktree.path())? {
            return Err(EvalError::Invalid(
                "refusing to replace an unregistered worktree directory".into(),
            ));
        }
        Ok(worktree)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn use_detached<T>(
        &self,
        sha: &str,
        task: impl FnOnce() -> Result<T, EvalError>,
    ) -> Result<T, EvalError> {
        let result = self.git.run(
            Some(self.checkout),
            [
                OsStr::new("worktree"),
                OsStr::new("add"),
                OsStr::new("--detach"),
                OsStr::new("--quiet"),
                self.path.as_os_str(),
                OsStr::new(sha),
            ],
            "worktree add",
            LOCAL_TIMEOUT,
        );
        let (result, cleanup) = match result {
            Ok(_) => (task(), self.remove()),
            Err(error) => (
                Err(error),
                self.registered().and_then(
                    |registered| {
                        if registered { self.remove() } else { Ok(()) }
                    },
                ),
            ),
        };
        match (result, cleanup) {
            (result, Ok(())) => result,
            (Ok(_), Err(cleanup)) => Err(cleanup),
            (Err(error), Err(cleanup)) => Err(EvalError::Invalid(format!(
                "{error}; worktree cleanup failed: {cleanup}"
            ))),
        }
    }

    fn registered(&self) -> Result<bool, EvalError> {
        let bytes = self.git.run(
            Some(self.checkout),
            ["worktree", "list", "--porcelain", "-z"],
            "worktree list",
            LOCAL_TIMEOUT,
        )?;
        Ok(bytes.split(|byte| *byte == 0).any(|field| {
            field.strip_prefix(b"worktree ") == Some(self.path.as_os_str().as_encoded_bytes())
        }))
    }

    fn prune(&self) -> Result<(), EvalError> {
        self.git.run(
            Some(self.checkout),
            ["worktree", "prune", "--expire", "now"],
            "worktree prune",
            LOCAL_TIMEOUT,
        )?;
        Ok(())
    }

    fn remove(&self) -> Result<(), EvalError> {
        self.git.run(
            Some(self.checkout),
            [
                OsStr::new("worktree"),
                OsStr::new("remove"),
                OsStr::new("--force"),
                self.path.as_os_str(),
            ],
            "worktree remove",
            LOCAL_TIMEOUT,
        )?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::expect_used)]
mod tests {
    use super::Worktree;
    use crate::corpus::{Cache, Repository, git::Git};
    use std::{fs, path::Path};
    use tempfile::tempdir;

    #[test]
    fn prepare_recovers_from_a_registered_worktree_whose_directory_vanished() {
        let root = tempdir().expect("create scratch directory");
        let git = Git::file_for_tests().expect("discover Git");
        let checkout = root.path().join("checkout");
        fs::create_dir(&checkout).expect("create checkout");
        for arguments in [
            ["init", "--quiet", "--object-format=sha1"].as_slice(),
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "Fixture",
            ],
        ] {
            run(&git, &checkout, arguments);
        }
        let repo: Repository = toml::from_str(
            r#"
id = "tiny"
url = "https://example.com/tiny"
sha = "0123456789012345678901234567890123456789"
language = "rust"
loc_band = "10k"
license = "MIT"
"#,
        )
        .expect("parse repository");
        let cache = Cache::open(Some(&root.path().join("cache"))).expect("open cache");
        let work = cache.directory_entry("work", &repo).expect("work path");
        git.run(
            Some(&checkout),
            [
                "worktree".as_ref(),
                "add".as_ref(),
                "--detach".as_ref(),
                "--quiet".as_ref(),
                work.as_os_str(),
                "HEAD".as_ref(),
            ],
            "worktree add",
            super::LOCAL_TIMEOUT,
        )
        .expect("register worktree");
        fs::remove_dir_all(&work).expect("simulate a vanished directory");

        let worktree = Worktree::prepare(&git, &cache, &repo, &checkout)
            .expect("stale registration is pruned");
        assert_eq!(worktree.path(), work);
    }

    fn run(git: &Git, directory: &Path, arguments: &[&str]) {
        git.run(Some(directory), arguments, "fixture", super::LOCAL_TIMEOUT)
            .expect("fixture Git command succeeds");
    }
}
