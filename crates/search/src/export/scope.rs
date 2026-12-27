use super::{BaseTree, ExportError, ExportRequest};
use crate::{deadline::Deadline, read_verified};
use rhumbly_core::{Freshness, RelativePath};
use rhumbly_store::{CallSnapshot, FileState};
use rhumbly_workspace::{WalkLimits, WalkedFile, Workspace, stat_regular_file, walk_until};
use std::path::Path;

pub(super) struct Scope<'a> {
    root: &'a Path,
    files: Vec<WalkedFile>,
}

impl Scope<'_> {
    pub(super) fn includes(&self, path: &RelativePath) -> bool {
        self.files
            .binary_search_by(|file| file.path.cmp(path))
            .is_ok()
            && stat_regular_file(self.root, path).is_ok_and(|metadata| metadata.is_some())
    }
}

pub(super) fn check<'a>(
    workspace: &'a Workspace,
    source: &CallSnapshot<'_>,
    request: &ExportRequest<'_>,
    deadline: Deadline,
) -> Result<(Option<Scope<'a>>, Freshness), ExportError> {
    if let Some(spec) = request.revision {
        let selected = BaseTree::resolve(workspace, spec)?;
        if Some(&selected.revision) != source.generation.revision.as_ref() {
            return Err(ExportError::RevisionUnavailable);
        }
    }
    let limits = WalkLimits::default();
    let Some(walk) = walk_until(workspace, &limits, || deadline.expired())? else {
        return timeout(request);
    };
    let incomplete = walk.skipped.unreadable > 0
        || walk.skipped.ignore_errors > 0
        || walk.skipped.too_deep > 0
        || walk.skipped.invalid_paths > 0;
    let freshness = compare(workspace, source, &walk.files, deadline, limits);
    let Some(freshness) = freshness else {
        return timeout(request);
    };
    let freshness = match (freshness, incomplete) {
        (Freshness::Fresh, true) => Freshness::Partial,
        _ => freshness,
    };
    match (request.strict, freshness) {
        (true, Freshness::Stale) => return Err(ExportError::Stale),
        (true, Freshness::Partial) => return Err(ExportError::IncompleteScope),
        _ => {}
    }
    Ok((
        Some(Scope {
            root: &workspace.root,
            files: walk.files,
        }),
        freshness,
    ))
}

fn compare(
    workspace: &Workspace,
    source: &CallSnapshot<'_>,
    current: &[WalkedFile],
    deadline: Deadline,
    limits: WalkLimits,
) -> Option<Freshness> {
    if source.generation.revision != workspace.revision || source.files.len() != current.len() {
        return Some(Freshness::Stale);
    }
    let mut buffer = Vec::new();
    let mut read = 0_u64;
    for (stored, current) in source.files.iter().zip(current) {
        if deadline.expired() {
            return None;
        }
        if stored.path != current.path || stored.size != current.size {
            return Some(Freshness::Stale);
        }
        if let Some(hash) = &stored.content_hash {
            if !read_verified(&workspace.root, stored, hash, &mut buffer) {
                return Some(Freshness::Stale);
            }
            read = read.saturating_add(stored.size);
            if read > limits.max_total_bytes {
                return Some(Freshness::Partial);
            }
        } else if stored.file_state == FileState::Unstable || stored.mtime_ns != current.mtime_ns {
            return Some(Freshness::Stale);
        }
    }
    (!deadline.expired()).then_some(Freshness::Fresh)
}

fn timeout(
    request: &ExportRequest<'_>,
) -> Result<(Option<Scope<'static>>, Freshness), ExportError> {
    if request.strict {
        Err(ExportError::FreshnessTimeout)
    } else {
        Ok((None, Freshness::Partial))
    }
}
