//! Dependency preparation and explicit cache settings for the added SCIP tools.
use crate::{
    EvalError,
    corpus::{
        Cache, Repository,
        cache::{ensure_directory, regular_or_missing},
    },
    scratch::Scratch,
};
use serde::Serialize;
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const GOTOOLCHAIN: &str = "local";

#[derive(Serialize)]
pub(super) struct Setup {
    dependencies: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    goflags: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gotoolchain: Option<&'static str>,
}

impl Setup {
    fn dependencies(dependencies: &'static str) -> Self {
        Self {
            dependencies,
            goflags: None,
            gotoolchain: None,
        }
    }
}

/// Fresh, private HOME and TMPDIR for the index command.
pub(super) struct Steps {
    index: Scratch,
}

impl Steps {
    pub(super) fn new(cache: &Cache, repo: &Repository) -> Result<Self, EvalError> {
        let base = dependency_cache(cache, repo, "environment")?;
        Ok(Self {
            index: Scratch::create_in(&base)?,
        })
    }
}

pub(super) fn minimal_environment(command: &mut Command, path: &OsStr, home: &Path) {
    command
        .env_clear()
        .env("PATH", path)
        .env(
            "LANG",
            std::env::var_os("LANG").unwrap_or_else(|| "C".into()),
        )
        .env("HOME", home)
        .env("TMPDIR", home);
}

pub(super) fn prepare(
    cache: &Cache,
    repo: &Repository,
    work: &Path,
    path: &OsStr,
    steps: &Steps,
    index: &mut Command,
) -> Result<Option<Setup>, EvalError> {
    minimal_environment(index, path, steps.index.path());
    Ok(Some(match repo.language.as_str() {
        "typescript" | "javascript" => {
            index.args(["index", "--no-progress-bar"]);
            if repo.language == "javascript" {
                index.arg("--infer-tsconfig");
            }
            Setup::dependencies("skipped_policy_no_node_install")
        }
        "python" => {
            index.args([
                "index",
                "--project-name",
                &repo.id,
                "--project-version",
                &repo.sha,
            ]);
            Setup::dependencies("skipped_no_pip_install")
        }
        "go" => prepare_go(cache, repo, work, index)?,
        _ => return Ok(None),
    }))
}

pub(super) fn run_to_index_file(
    index: &mut Command,
    destination: &Path,
    name: &'static str,
    run: impl FnOnce(&mut Command, &'static str) -> Result<(), EvalError>,
) -> Result<(), EvalError> {
    let parent = destination
        .parent()
        .ok_or_else(|| EvalError::Invalid("invalid SCIP destination".into()))?;
    let scratch = Scratch::create_in(parent)?;
    let output = scratch.path().join("index.scip");
    run(index.arg("--output").arg(&output), name)?;
    if !regular_or_missing(&output)? {
        return Err(EvalError::Invalid(format!(
            "{name} did not produce index.scip"
        )));
    }
    regular_or_missing(destination)?;
    fs::rename(output, destination)?;
    Ok(())
}

fn prepare_go(
    cache: &Cache,
    repo: &Repository,
    work: &Path,
    index: &mut Command,
) -> Result<Setup, EvalError> {
    if !regular_or_missing(&work.join("go.mod"))? {
        return Err(EvalError::Invalid(
            "scip-go requires go.mod at the repository root".into(),
        ));
    }
    let goflags = if regular_or_missing(&work.join("go.sum"))? {
        "-mod=readonly"
    } else {
        "-mod=mod"
    };
    let cache = dependency_cache(cache, repo, "go")?;
    index
        .args(["index", "--module-version", &repo.sha])
        .envs([
            ("GOFLAGS", goflags),
            ("CGO_ENABLED", "0"),
            ("GOPROXY", "https://proxy.golang.org"),
            (
                "GOSUMDB",
                "sum.golang.org https://proxy.golang.org/sumdb/sum.golang.org",
            ),
            ("GOVCS", "*:off"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GOTOOLCHAIN", GOTOOLCHAIN),
            ("GOENV", "off"),
            ("GOWORK", "off"),
        ])
        .env("GOPATH", &cache)
        .env("GOMODCACHE", cache.join("mod"))
        .env("GOCACHE", cache.join("build"));
    // The Go package loader fetches missing modules under the truth build's network opt-in.
    Ok(Setup {
        dependencies: "resolved_by_go",
        goflags: Some(goflags),
        gotoolchain: Some(GOTOOLCHAIN),
    })
}

fn dependency_cache(cache: &Cache, repo: &Repository, runtime: &str) -> Result<PathBuf, EvalError> {
    let directory = cache.directory_entry(runtime, repo)?;
    ensure_directory(&directory)?;
    Ok(directory)
}

#[cfg(all(test, unix))]
#[path = "setup_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "setup_language_tests.rs"]
mod language_tests;
