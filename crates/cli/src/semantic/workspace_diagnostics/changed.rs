//! `--changed`: the sweep restricted to files that differ from HEAD.

use anyhow::ensure;
use rhumbly_core::{Language, RelativePath};
use rhumbly_workspace::{WalkedFile, Workspace};
use serde::{Serialize, Serializer};
use std::collections::BTreeSet;

const MAX_STATUS_PATHS: usize = 10_000;

/// Marks a report as limited to changed files and counts them.
pub(super) struct ChangedScope {
    files: usize,
}

impl ChangedScope {
    /// The first line of compact output. A cut list is never reported as clean.
    pub(super) fn header(&self, truncated: bool) -> String {
        let cut = if truncated { " (truncated)" } else { "" };
        match self.files {
            0 if !truncated => "no changed files to check".to_owned(),
            1 => format!("1 changed file{cut}"),
            files => format!("{files} changed files{cut}"),
        }
    }
}

impl Serialize for ChangedScope {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str("changed")
    }
}

/// The paths that Git reports as staged, unstaged or untracked.
pub(super) struct ChangedPaths {
    paths: BTreeSet<RelativePath>,
    pub(super) truncated: bool,
}

impl ChangedPaths {
    pub(super) fn read(workspace: &Workspace) -> anyhow::Result<Self> {
        ensure!(
            workspace.git_dir.is_some(),
            "--changed requires a Git repository"
        );
        let status = rhumbly_workspace::git::status(workspace, MAX_STATUS_PATHS)?;
        Ok(Self {
            paths: status.paths.into_iter().map(|entry| entry.path).collect(),
            truncated: status.truncated,
        })
    }

    /// Keeps the walked files of a selected language that changed. Deleted paths are not walked.
    pub(super) fn restrict(
        &self,
        walked: &mut Vec<WalkedFile>,
        selected: Option<Language>,
    ) -> ChangedScope {
        walked.retain(|file| {
            self.paths.contains(&file.path)
                && Language::for_path(&file.path)
                    .is_some_and(|kind| selected.is_none_or(|selected| selected == kind))
        });
        ChangedScope {
            files: walked.len(),
        }
    }
}
