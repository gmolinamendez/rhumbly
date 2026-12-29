use super::config::{Expected, load};
use anyhow::{Context, Result, ensure};
use assert_cmd::Command;
use rhumbly_adapters::lsp_live::{LspLiveError, LspServerPreset, ServerTrust};
use rhumbly_core::RelativePath;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Output,
    time::Duration,
};
use tempfile::{Builder, TempDir};

#[path = "runner/support.rs"]
mod support;
pub(super) use support::json;
use support::{copy_tree, init_git, is_executable, rhumbly, same_executable};

pub struct Fixture {
    temp: TempDir,
    repo: PathBuf,
    pub language: &'static str,
    pub root: PathBuf,
    pub expected: Expected,
    pub source: String,
    pub index: Output,
}

impl Fixture {
    pub fn new(repo: &Path, language: &'static str) -> Result<Self> {
        let original = repo.join("eval/fixtures/parity").join(language);
        for ancestor in [
            repo.join("eval"),
            repo.join("eval/fixtures"),
            repo.join("eval/fixtures/parity"),
            original.clone(),
        ] {
            ensure!(
                fs::symlink_metadata(&ancestor)?.is_dir(),
                "fixture directory must not be a symlink"
            );
        }
        let truth = original.join("expected.toml");
        ensure!(
            fs::symlink_metadata(&truth)?.is_file(),
            "fixture truth must be a regular file"
        );
        let expected: Expected = load(&truth)?;
        expected.validate()?;
        let parent = env::var_os("RHUMBLY_TEST_SECURE_TOOL_DIR")
            .or_else(|| env::var_os("HOME"))
            .or_else(|| env::var_os("USERPROFILE"))
            .context(
                "set RHUMBLY_TEST_SECURE_TOOL_DIR, HOME or USERPROFILE to a trusted directory",
            )?;
        let temp = Builder::new()
            .prefix("rhumbly-parity-")
            .tempdir_in(parent)?;
        let root = temp.path().canonicalize()?.join("fixture");
        copy_tree(&original, &root)?;
        let source = fs::read_to_string(root.join(&expected.source))?;
        init_git(&root)?;
        let index = rhumbly(&root).arg("index").output()?;
        Ok(Self {
            temp,
            repo: repo.to_owned(),
            language,
            root,
            expected,
            source,
            index,
        })
    }

    pub fn isolated(&self) -> Result<Self> {
        Self::new(&self.repo, self.language)
    }

    pub fn rhumbly(&self) -> Command {
        rhumbly(&self.root)
    }

    pub fn project_dependencies(&self) -> Result<Output> {
        let original = self.repo.join("eval/fixtures/parity/project-model");
        ensure!(
            fs::symlink_metadata(&original)?.is_dir(),
            "project-model fixture root"
        );
        let original = original.join(self.language);
        ensure!(
            fs::symlink_metadata(&original)?.is_dir(),
            "project-model fixture directory"
        );
        let root = self.temp.path().canonicalize()?.join("dependency-fixture");
        copy_tree(&original, &root)?;
        json(&rhumbly(&root).arg("index").output()?)?;
        Ok(rhumbly(&root).arg("deps").output()?)
    }

    pub fn laravel_application(&self) -> Result<(PathBuf, PathBuf, Output)> {
        let original = self.repo.join("eval/fixtures/parity/laravel");
        ensure!(
            fs::symlink_metadata(&original)?.is_dir(),
            "Laravel fixture directory"
        );
        let root = self.temp.path().canonicalize()?.join("laravel-fixture");
        // Three rows share this fixture, so only the first one copies and indexes it.
        if !root.exists() {
            copy_tree(&original, &root)?;
            json(&rhumbly(&root).arg("index").output()?)?;
        }
        let output = rhumbly(&root)
            .args([
                "app",
                "--adapter",
                rhumbly_adapters::application::LARAVEL_ADAPTER_ID,
            ])
            .output()?;
        let truth = original.join("expected.toml");
        ensure!(
            fs::symlink_metadata(&truth)?.is_file(),
            "Laravel fixture truth file"
        );
        Ok((root, truth, output))
    }

    pub fn registry(&self) -> Result<PathBuf> {
        let path = self.temp.path().join("registry.json");
        if !path.exists() {
            let setup = self
                .rhumbly()
                .args(["registry", "add", "fixture"])
                .arg(&self.root)
                .arg("--registry")
                .arg(&path)
                .output()?;
            ensure!(
                setup.status.success(),
                "registry setup exited unsuccessfully"
            );
        }
        Ok(path)
    }

    pub fn with_modified_source(&self, command: &mut Command) -> Result<Output> {
        let path = self.root.join(&self.expected.source);
        fs::write(
            &path,
            self.source.replace(&self.expected.symbol, "parity_changed"),
        )?;
        let output = command.output();
        fs::write(path, &self.source)?;
        Ok(output?)
    }

    pub fn with_git_status(&self, command: &mut Command) -> Result<Output> {
        let path = self.root.join(&self.expected.source);
        let staged = self.source.replace(&self.expected.symbol, "parity_staged");
        fs::write(&path, staged)?;
        let added = std::process::Command::new("git")
            .current_dir(&self.root)
            .args(["add", "--"])
            .arg(&self.expected.source)
            .output()?;
        ensure!(added.status.success(), "stage parity Git fixture change");
        fs::write(
            &path,
            self.source.replace(&self.expected.symbol, "parity_changed"),
        )?;
        let output = command.output();
        fs::write(path, &self.source)?;
        Ok(output?)
    }

    pub fn compare_generations(&self) -> Result<Output> {
        let path = self.root.join(&self.expected.source);
        fs::write(
            &path,
            self.source.replace(&self.expected.symbol, "parity_changed"),
        )?;
        let indexed = rhumbly(&self.root).arg("index").output();
        fs::write(&path, &self.source)?;
        ensure!(
            indexed?.status.success(),
            "second generation indexing failed"
        );
        Ok(rhumbly(&self.root).arg("diff").output()?)
    }

    pub fn ingest_trace(&self) -> Result<Output> {
        let trace = serde_json::json!({
            "resourceSpans": [{
                "scopeSpans": [{
                    "spans": [{
                        "spanId": "0000000000000001",
                        "name": self.expected.symbol,
                        "startTimeUnixNano": "10",
                        "endTimeUnixNano": "20",
                        "attributes": [
                            {"key": "code.filepath", "value": {"stringValue": self.root.join(&self.expected.source).to_string_lossy()}},
                            {"key": "code.lineno", "value": {"intValue": self.expected.definition_line.to_string()}},
                            {"key": "code.function", "value": {"stringValue": self.expected.symbol}},
                            {"key": "custom.private", "value": {"stringValue": "must-not-be-persisted"}}
                        ]
                    }]
                }]
            }]
        });
        let path = self.temp.path().join("parity-trace.json");
        fs::write(&path, serde_json::to_vec(&trace)?)?;
        let ingested = rhumbly(&self.root)
            .args(["traces", "ingest"])
            .arg(path)
            .output()?;
        ensure!(ingested.status.success(), "trace ingestion failed");
        Ok(rhumbly(&self.root).args(["traces", "list"]).output()?)
    }

    pub fn missing_tool(&self, needs: &str) -> Result<Option<String>> {
        if needs == "lsp" {
            let source = RelativePath::new(&self.expected.source)?;
            let preset = LspServerPreset::for_path(&source);
            let name = preset
                .command
                .context("fixture language has no LSP preset")?;
            return match preset.approve(None, Vec::new(), &self.root) {
                Err(LspLiveError::InvalidExecutable(
                    "language server not found or not executable",
                )) => Ok(Some(format!("{name} unavailable on PATH"))),
                Ok(ServerTrust::ExplicitlyApproved { command, .. }) if name == "rust-analyzer" => {
                    self.missing_rustup_component(Path::new(&command))
                }
                _ => Ok(None), // Rhumbly reports trust rejections when running the command.
            };
        }

        let installed = env::var_os("PATH").is_some_and(|paths| {
            env::split_paths(&paths)
                .filter(|dir| dir.is_absolute())
                .any(|dir| is_executable(&dir.join(needs)))
        });
        Ok((!installed).then(|| format!("{needs} unavailable on PATH")))
    }
    fn missing_rustup_component(&self, analyzer: &Path) -> Result<Option<String>> {
        let rustup = analyzer.with_file_name("rustup");
        if !same_executable(analyzer, &rustup) {
            return Ok(None);
        }
        let pin: ToolchainPin = load(&self.root.join("rust-toolchain.toml"))?;
        let listing = Command::new(rustup)
            .args(["toolchain", "list", "--verbose"])
            .current_dir(&self.root)
            .timeout(Duration::from_secs(5))
            .output()?;
        ensure!(
            listing.status.success(),
            "could not enumerate installed Rust toolchains"
        );
        let installed = String::from_utf8(listing.stdout)?.lines().any(|line| {
            let Some((name, rest)) = line.split_once(char::is_whitespace) else {
                return false;
            };
            if name != pin.toolchain.channel
                && !name
                    .strip_prefix(&pin.toolchain.channel)
                    .is_some_and(|suffix| suffix.starts_with('-'))
            {
                return false;
            }
            let location = rest.trim_start();
            let location = if location.starts_with('(') {
                location.split_once(") ").map_or(location, |(_, path)| path)
            } else {
                location
            };
            is_executable(&Path::new(location.trim()).join("bin/rust-analyzer"))
        });
        Ok((!installed).then(|| {
            format!(
                "rust-analyzer component unavailable for Rust {}",
                pin.toolchain.channel
            )
        }))
    }
}

#[derive(serde::Deserialize)]
struct ToolchainPin {
    toolchain: Channel,
}

#[derive(serde::Deserialize)]
struct Channel {
    channel: String,
}
