//! One freshness cycle: compare the worktree with the published generation and publish
//! when something the watcher or the metadata walk can see has changed.

mod merge;

use self::merge::merge;
use crate::{
    IndexError, IndexLimits, PublishedState, extraction, observed::ObservedFiles, read_published,
};
use rhumbly_core::{ContentHash, ExtractionCounts, RelativePath, Revision};
use rhumbly_store::{FileRecord, FileState, GenerationId};
use rhumbly_workspace::walk;
use std::{collections::HashSet, path::Path, time::Instant};

const LIST_CAP: usize = 1_000;

/// Why a watch cycle ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconcileReason {
    /// Watcher events arrived.
    Event,
    /// The metadata interval ran.
    Interval,
}

impl ReconcileReason {
    /// Stable label for the watch event.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Interval => "interval",
        }
    }
}

/// A same-hash path change inside one cycle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rename {
    /// Path that disappeared.
    pub from: RelativePath,
    /// Path that appeared with the same content hash.
    pub to: RelativePath,
}

/// One published watch generation.
#[derive(Debug)]
pub struct WatchEvent {
    /// Generation published by this cycle.
    pub generation: GenerationId,
    /// Revision stored with that generation.
    pub revision: Option<Revision>,
    /// Whether `revision` differs from the previous generation.
    pub revision_changed: bool,
    /// Added paths, capped.
    pub added: Vec<RelativePath>,
    /// Modified paths, capped.
    pub modified: Vec<RelativePath>,
    /// Deleted paths, capped. Renames are not included.
    pub deleted: Vec<RelativePath>,
    /// Same-hash delete-and-add pairs, capped.
    pub renamed: Vec<Rename>,
    /// Exact added-path count.
    pub added_count: usize,
    /// Exact modified-path count.
    pub modified_count: usize,
    /// Exact deleted-path count.
    pub deleted_count: usize,
    /// Exact rename count.
    pub renamed_count: usize,
    /// Unstable records included in the generation.
    pub unstable: usize,
    /// Extraction counters for this cycle.
    pub extraction: ExtractionCounts,
    /// Nonfatal store maintenance notes.
    pub maintenance_warnings: Vec<String>,
    /// Cycle duration in milliseconds.
    pub elapsed_ms: u128,
    /// What woke this cycle.
    pub reconcile: ReconcileReason,
    /// Path classes cut at [`LIST_CAP`], in list order.
    pub truncated: Vec<&'static str>,
}

/// Compares the workspace with the published generation and publishes when it changed.
///
/// `hints` are paths the watcher reported. Those hashable paths are read even when size
/// and mtime match. This function does not take the writer lock.
pub fn reconcile_once(
    start: &Path,
    hints: &[RelativePath],
    reason: ReconcileReason,
    limits: &IndexLimits,
) -> Result<Option<WatchEvent>, IndexError> {
    let started = Instant::now();
    let (workspace, generation, published) = published_files(start)?;
    let current = walk(&workspace, &limits.walk)?;
    let hinted: HashSet<&RelativePath> = hints.iter().collect();
    let mut store_parts = crate::open_store(&workspace, &workspace.index_dir())?;
    let mut extractions =
        extraction::Pending::new(store_parts.1.existing_extractions()?, limits, started);
    let mut observed = ObservedFiles::default();
    let mut cycle = merge(
        &workspace.root,
        published,
        current.files,
        &hinted,
        limits,
        &mut observed,
        &mut extractions,
    )?;
    let renamed = pair_renames(
        &mut cycle.added,
        &mut cycle.deleted,
        &cycle.added_hashes,
        &cycle.deleted_hashes,
    );
    let revision_changed = generation.revision != workspace.revision;
    if !revision_changed
        && cycle.added.is_empty()
        && cycle.modified.is_empty()
        && cycle.deleted.is_empty()
        && renamed.is_empty()
        && extractions.new.is_empty()
        && !cycle.metadata_refreshed
    {
        return Ok(None);
    }
    let unstable = cycle
        .files
        .iter()
        .filter(|file| file.file_state == FileState::Unstable)
        .count();
    let (generation_id, maintenance) = store_parts.1.publish_with_extractions(
        workspace.revision.as_ref(),
        cycle.files,
        &extractions.new,
        &extractions.reused,
        &crate::current_extractor_ids(),
    )?;
    Ok(Some(finish(
        Finished {
            generation: generation_id,
            revision: workspace.revision,
            revision_changed,
            unstable,
            extraction: extractions.counts,
            maintenance_warnings: maintenance.warnings,
            elapsed_ms: started.elapsed().as_millis(),
            reconcile: reason,
        },
        Paths {
            added: cycle.added,
            modified: cycle.modified,
            deleted: cycle.deleted,
            renamed,
        },
    )))
}

fn published_files(
    start: &Path,
) -> Result<
    (
        rhumbly_workspace::Workspace,
        rhumbly_store::PublishedGeneration,
        Vec<FileRecord>,
    ),
    IndexError,
> {
    match read_published(start)? {
        PublishedState::Unavailable(_) => Err(IndexError::NotIndexed),
        PublishedState::RootMismatch { workspace, .. } => {
            match crate::open_store(&workspace, &workspace.index_dir()) {
                Err(error) => Err(error),
                Ok(_) => Err(IndexError::Internal),
            }
        }
        PublishedState::Available {
            workspace,
            snapshot,
        } => Ok((workspace, snapshot.0, snapshot.1)),
    }
}

struct Paths {
    added: Vec<RelativePath>,
    modified: Vec<RelativePath>,
    deleted: Vec<RelativePath>,
    renamed: Vec<Rename>,
}

struct Finished {
    generation: GenerationId,
    revision: Option<Revision>,
    revision_changed: bool,
    unstable: usize,
    extraction: ExtractionCounts,
    maintenance_warnings: Vec<String>,
    elapsed_ms: u128,
    reconcile: ReconcileReason,
}

fn pair_renames(
    added: &mut Vec<RelativePath>,
    deleted: &mut Vec<RelativePath>,
    added_hashes: &[(RelativePath, ContentHash)],
    deleted_hashes: &[(RelativePath, ContentHash)],
) -> Vec<Rename> {
    let mut adds = added_hashes.to_vec();
    adds.sort_by(|left, right| left.0.cmp(&right.0));
    let mut deletes = deleted_hashes.to_vec();
    deletes.sort_by(|left, right| left.0.cmp(&right.0));
    let mut used = vec![false; adds.len()];
    let mut from_paths = HashSet::new();
    let mut to_paths = HashSet::new();
    let mut renames = Vec::new();
    for (from, hash) in &deletes {
        let Some(index) = adds
            .iter()
            .enumerate()
            .find(|(index, add)| !used[*index] && add.1 == *hash)
            .map(|(index, _)| index)
        else {
            continue;
        };
        used[index] = true;
        let to = adds[index].0.clone();
        from_paths.insert(from.clone());
        to_paths.insert(to.clone());
        renames.push(Rename {
            from: from.clone(),
            to,
        });
    }
    added.retain(|path| !to_paths.contains(path));
    deleted.retain(|path| !from_paths.contains(path));
    renames
}

fn finish(published: Finished, mut paths: Paths) -> WatchEvent {
    paths.added.sort();
    paths.modified.sort();
    paths.deleted.sort();
    paths
        .renamed
        .sort_by(|left, right| (&left.from, &left.to).cmp(&(&right.from, &right.to)));
    let mut truncated = Vec::new();
    let added_count = cap("added", &mut paths.added, &mut truncated);
    let modified_count = cap("modified", &mut paths.modified, &mut truncated);
    let deleted_count = cap("deleted", &mut paths.deleted, &mut truncated);
    let renamed_count = paths.renamed.len();
    if renamed_count > LIST_CAP {
        paths.renamed.truncate(LIST_CAP);
        truncated.push("renamed");
    }
    WatchEvent {
        generation: published.generation,
        revision: published.revision,
        revision_changed: published.revision_changed,
        added: paths.added,
        modified: paths.modified,
        deleted: paths.deleted,
        renamed: paths.renamed,
        added_count,
        modified_count,
        deleted_count,
        renamed_count,
        unstable: published.unstable,
        extraction: published.extraction,
        maintenance_warnings: published.maintenance_warnings,
        elapsed_ms: published.elapsed_ms,
        reconcile: published.reconcile,
        truncated,
    }
}

fn cap(
    name: &'static str,
    paths: &mut Vec<RelativePath>,
    truncated: &mut Vec<&'static str>,
) -> usize {
    let count = paths.len();
    if count > LIST_CAP {
        paths.truncate(LIST_CAP);
        truncated.push(name);
    }
    count
}
