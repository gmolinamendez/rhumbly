//! Bounded inspection of the current filesystem and Git identity.
mod manifests;
pub(crate) mod scan;
mod submodules;

use crate::{WorkspaceError, WorkspaceKind, discover_worktree, open_regular_file};
use rhumbly_core::{RelativePath, Revision};
use serde::Serialize;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

pub use manifests::{Manifest, ManifestKind};
pub use submodules::Submodule;

const MAX_DEPTH: usize = 32;
const MAX_PATH_BYTES: usize = 1024;
const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_READ_BYTES: u64 = 8 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 512 * 1024;
const MAX_RECORDS: usize = 1024;

/// Observed workspace identity and topology. Paths in lists are root-relative.
#[derive(Debug, Serialize)]
pub struct WorkspaceTopology {
    #[serde(serialize_with = "rhumbly_core::serialize_simplified")]
    pub root: PathBuf,
    pub git: Option<GitTopology>,
    pub submodules: Vec<Submodule>,
    pub nested_repositories: Vec<RelativePath>,
    pub manifests: Vec<Manifest>,
    pub truncated: bool,
}

/// Git identity of the selected worktree.
#[derive(Debug, Serialize)]
pub struct GitTopology {
    pub kind: WorktreeKind,
    pub revision: Option<Revision>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeKind {
    Main,
    Linked,
}

/// Inspects one Git worktree or plain directory without opening or creating an Rhumbly index.
pub fn discover_topology(start: &Path) -> Result<WorkspaceTopology, WorkspaceError> {
    let workspace = discover_worktree(start, true)?;
    let git = match workspace.kind {
        WorkspaceKind::Plain => None,
        WorkspaceKind::Git { is_linked_worktree } => Some(GitTopology {
            revision: workspace.revision,
            kind: if is_linked_worktree {
                WorktreeKind::Linked
            } else {
                WorktreeKind::Main
            },
        }),
    };
    scan::inspect(WorkspaceTopology {
        root: workspace.root,
        git,
        manifests: Vec::new(),
        nested_repositories: Vec::new(),
        submodules: Vec::new(),
        truncated: false,
    })
}

#[derive(Default)]
pub(crate) struct Budget {
    bytes_read: u64,
    output_bytes: usize,
    records: usize,
    pub(crate) truncated: bool,
}

impl Budget {
    pub(crate) fn read(&mut self, root: &Path, path: &RelativePath) -> Option<Vec<u8>> {
        let result = open_regular_file(root, path).and_then(|file| {
            let Some(file) = file else { return Ok(None) };
            let limit = MAX_FILE_BYTES.min(MAX_READ_BYTES.saturating_sub(self.bytes_read));
            if file.metadata()?.len() > limit {
                self.truncated = true;
                return Ok(None);
            }
            let mut bytes = Vec::new();
            let result = file.take(limit + 1).read_to_end(&mut bytes);
            self.bytes_read += bytes.len() as u64;
            result?;
            if bytes.len() as u64 > limit {
                self.truncated = true;
                return Ok(None);
            }
            Ok(Some(bytes))
        });
        match result {
            Ok(bytes) => bytes,
            Err(_) => {
                self.truncated = true;
                None
            }
        }
    }

    fn admit(&mut self, bytes: usize) -> bool {
        if self.records == MAX_RECORDS || self.output_bytes + bytes > MAX_OUTPUT_BYTES {
            self.truncated = true;
            return false;
        }
        self.records += 1;
        self.output_bytes += bytes;
        true
    }
}

pub(crate) fn safe_path(value: &str) -> Option<RelativePath> {
    if value.len() > MAX_PATH_BYTES
        || value.contains(['\\', ':'])
        || value.chars().any(char::is_control)
        || value.split('/').any(|part| {
            part.eq_ignore_ascii_case(".git")
                || part.eq_ignore_ascii_case(".rhumbly")
                || (cfg!(windows) && part.ends_with(['.', ' ']))
        })
    {
        return None;
    }
    RelativePath::new(value).ok()
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}
