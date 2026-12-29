use crate::{IndexError, PublishedState, hashing, published::read_with};
use rhumbly_core::{Freshness, RelativePath, Revision};
use rhumbly_store::{FileRecord, FileState, GenerationId, PublishedSnapshot};
use rhumbly_workspace::{WalkLimits, WalkedFile, Workspace, walk};
use std::{cmp::Ordering, path::Path};

mod coverage;
mod paths;
pub use coverage::{StatusCoverage, StatusLanguageCoverage};
pub use paths::{
    FileStatus, FileStatusState, MAX_STATUS_PATHS, PathStatusReport, StatusPathsError,
    status_paths, status_paths_with_limits,
};

const EXAMPLE_LIMIT: usize = 20;

/// Why the index is unavailable for the current workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusReason {
    /// The index belongs to another canonical workspace root.
    RootMismatch,
}

impl StatusReason {
    /// Returns the stable status reason label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RootMismatch => "root_mismatch",
        }
    }
}

/// Current workspace changes relative to the pinned published generation.
/// Edits that preserve both size and mtime can evade detection because status
/// skips rehashing files with matching metadata.
#[derive(Debug)]
pub struct StatusReport {
    /// Whether the published index matches the current worktree.
    pub freshness: Freshness,
    /// Reason when the index is unavailable for this workspace.
    pub reason: Option<StatusReason>,
    /// Recovery instructions when the index belongs to another root.
    pub remedy: Option<String>,
    /// Pinned generation, if an index has been published.
    pub generation: Option<GenerationId>,
    /// Current Git revision.
    pub revision: Option<Revision>,
    /// Whether the current revision differs from the published revision.
    pub revision_changed: bool,
    /// Number of new files.
    pub added: usize,
    /// Number of changed files.
    pub modified: usize,
    /// Unstable records counted as modified.
    pub unstable: usize,
    /// Number of removed files.
    pub deleted: usize,
    /// First 20 added paths.
    pub added_paths: Vec<RelativePath>,
    /// First 20 modified paths.
    pub modified_paths: Vec<RelativePath>,
    /// First 20 deleted paths.
    pub deleted_paths: Vec<RelativePath>,
    /// Directories at the depth limit whose contents were not walked.
    pub too_deep: usize,
    /// Optional extraction and workspace manifest coverage.
    pub coverage: Option<StatusCoverage>,
}

impl StatusReport {
    fn unavailable(revision: Option<Revision>, reason: Option<StatusReason>) -> Self {
        Self {
            freshness: Freshness::Unavailable,
            reason,
            remedy: None,
            generation: None,
            revision,
            revision_changed: false,
            added: 0,
            modified: 0,
            unstable: 0,
            deleted: 0,
            added_paths: Vec::new(),
            modified_paths: Vec::new(),
            deleted_paths: Vec::new(),
            too_deep: 0,
            coverage: None,
        }
    }
}

/// Compares the workspace with a consistently read published generation.
pub fn status(start: &Path) -> Result<StatusReport, IndexError> {
    status_inner(start, false)
}

/// Compares the workspace and includes extraction and manifest coverage.
pub fn status_with_coverage(start: &Path) -> Result<StatusReport, IndexError> {
    status_inner(start, true)
}

fn status_inner(start: &Path, include_coverage: bool) -> Result<StatusReport, IndexError> {
    let state = read_with(start, |_, store| {
        if include_coverage {
            Ok(coverage::pinned(store)?.map(|(snapshot, languages)| (snapshot, Some(languages))))
        } else {
            Ok(store.published_snapshot()?.map(|snapshot| (snapshot, None)))
        }
    })?;
    match state {
        PublishedState::Unavailable(workspace) => unavailable(workspace, None, include_coverage),
        PublishedState::RootMismatch {
            workspace,
            index_dir,
        } => unavailable(workspace, Some(&index_dir), include_coverage),
        PublishedState::Available {
            workspace,
            snapshot: (snapshot, languages),
        } => {
            let limits = WalkLimits::default();
            let current = walk(&workspace, &limits)?;
            let coverage =
                languages.map(|languages| StatusCoverage::new(languages, &current.files));
            let changes = Changes::compare(&workspace.root, snapshot, current.files, &limits)?;
            let revision_changed = changes.revision != workspace.revision;
            let mut report = changes.report(
                workspace.revision,
                revision_changed,
                current.skipped.too_deep,
            );
            report.coverage = coverage;
            Ok(report)
        }
    }
}

fn unavailable(
    workspace: Workspace,
    mismatch: Option<&Path>,
    include_coverage: bool,
) -> Result<StatusReport, IndexError> {
    let current = include_coverage
        .then(|| walk(&workspace, &WalkLimits::default()))
        .transpose()?;
    let mut report = StatusReport::unavailable(
        workspace.revision,
        mismatch.map(|_| StatusReason::RootMismatch),
    );
    report.remedy = mismatch.map(|index_dir| {
        format!(
            "delete {} and run `rhumbly init`",
            rhumbly_core::simplified(index_dir).display()
        )
    });
    if let Some(current) = current {
        report.coverage = Some(StatusCoverage::new(Vec::new(), &current.files));
        report.too_deep = current.skipped.too_deep;
    }
    Ok(report)
}

struct Changes {
    generation: GenerationId,
    revision: Option<Revision>,
    added: Examples,
    modified: Examples,
    deleted: Examples,
    unstable: usize,
}

impl Changes {
    fn compare(
        root: &Path,
        (generation, files): PublishedSnapshot,
        current: Vec<WalkedFile>,
        limits: &WalkLimits,
    ) -> Result<Self, IndexError> {
        let mut changes = Self {
            generation: generation.id,
            revision: generation.revision,
            added: Examples::default(),
            modified: Examples::default(),
            deleted: Examples::default(),
            unstable: 0,
        };
        let mut rehashed = 0_u64;
        let mut current = current.into_iter().peekable();
        for old in files {
            let ordering = |file: &WalkedFile| file.path.cmp(&old.path);
            while let Some(added) = current.next_if(|file| ordering(file) == Ordering::Less) {
                changes.added.push(added.path);
            }
            if let Some(now) = current.next_if(|file| ordering(file) == Ordering::Equal) {
                if old.file_state == FileState::Unstable {
                    changes.unstable += 1;
                    changes.modified.push(now.path);
                } else {
                    let (differs, bytes_read) = modified(root, &old, &now, limits.max_file_bytes);
                    rehashed = rehashed.saturating_add(bytes_read);
                    if rehashed > limits.max_total_bytes {
                        return Err(IndexError::TotalBytesExceeded(limits.max_total_bytes));
                    }
                    if differs {
                        changes.modified.push(now.path);
                    }
                }
            } else {
                changes.deleted.push(old.path);
            }
        }
        for added in current {
            changes.added.push(added.path);
        }
        Ok(changes)
    }

    fn report(
        self,
        revision: Option<Revision>,
        revision_changed: bool,
        too_deep: usize,
    ) -> StatusReport {
        let freshness = if revision_changed
            || self.added.count + self.modified.count + self.deleted.count != 0
        {
            Freshness::Stale
        } else {
            Freshness::Fresh
        };
        StatusReport {
            freshness,
            reason: None,
            remedy: None,
            generation: Some(self.generation),
            revision,
            revision_changed,
            added: self.added.count,
            modified: self.modified.count,
            unstable: self.unstable,
            deleted: self.deleted.count,
            added_paths: self.added.paths,
            modified_paths: self.modified.paths,
            deleted_paths: self.deleted.paths,
            too_deep,
            coverage: None,
        }
    }
}

#[derive(Default)]
struct Examples {
    count: usize,
    paths: Vec<RelativePath>,
}

impl Examples {
    fn push(&mut self, path: RelativePath) {
        self.count += 1;
        if self.paths.len() < EXAMPLE_LIMIT {
            self.paths.push(path);
        }
    }
}

/// Returns whether the file differs from its record and how many bytes were rehashed.
fn modified(root: &Path, stored: &FileRecord, now: &WalkedFile, max_bytes: u64) -> (bool, u64) {
    if (stored.size, stored.mtime_ns) == (now.size, now.mtime_ns) {
        return (false, 0);
    }
    let was_oversized = stored.file_state == FileState::Oversized;
    if now.oversized || was_oversized {
        return (
            (now.oversized && was_oversized) || stored.size != now.size,
            0,
        );
    }
    match hashing::observe(root, &now.path, max_bytes) {
        Ok(Some(after)) if after.hash.is_none() => {
            (after.changed || stored.size != after.size, after.bytes_read)
        }
        Ok(Some(after)) => (
            after.changed || stored.content_hash != after.hash,
            after.bytes_read,
        ),
        Ok(None) | Err(_) => (true, 0),
    }
}
