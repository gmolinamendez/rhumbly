//! CLI wiring for bounded versioned JSONL snapshot validation and import (FR-12).

use crate::output::Output;
use rhumbly_core::RepoId;
use rhumbly_index::snapshot_import::{SnapshotImportLimits, import_snapshot_jsonl};
use rhumbly_workspace::open_regular_path_no_follow;
use std::{fs, io::Write, path::PathBuf};

#[derive(clap::Args)]
pub(super) struct ImportArgs {
    /// Path to the versioned JSONL snapshot file.
    #[arg(long, value_name = "PATH")]
    input: PathBuf,
    /// Expected repository identifier scope (`header.repo_id`).
    #[arg(long, value_name = "ID")]
    repo_id: String,
}

impl ImportArgs {
    pub(super) fn run(self, output: &mut Output<impl Write>) -> anyhow::Result<()> {
        let expected_repo = RepoId::new(self.repo_id)?;
        let clean = self.input.components().as_path();
        let metadata = fs::symlink_metadata(clean)
            .map_err(|error| anyhow::anyhow!("cannot access {}: {error}", self.input.display()))?;
        if metadata.file_type().is_symlink() {
            anyhow::bail!("refusing symlinked snapshot input {}", self.input.display());
        }
        if !metadata.is_file() {
            anyhow::bail!(
                "snapshot input {} is not a regular file",
                self.input.display()
            );
        }
        let file = open_regular_path_no_follow(clean)?;
        let limits = SnapshotImportLimits::default();
        let validated = import_snapshot_jsonl(file, &expected_repo, &limits)?;
        output.snapshot_import(&self.input, &validated)
    }
}
