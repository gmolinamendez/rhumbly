use crate::{IndexError, IndexLimits, extraction, observed::ObservedFiles};
use rhumbly_core::{ContentHash, RelativePath, language_for_path};
use rhumbly_store::{FileRecord, FileState};
use rhumbly_workspace::WalkedFile;
use std::{cmp::Ordering, collections::HashSet, path::Path};

pub(super) struct Cycle {
    pub(super) files: Vec<FileRecord>,
    pub(super) added: Vec<RelativePath>,
    pub(super) modified: Vec<RelativePath>,
    pub(super) deleted: Vec<RelativePath>,
    pub(super) added_hashes: Vec<(RelativePath, ContentHash)>,
    pub(super) deleted_hashes: Vec<(RelativePath, ContentHash)>,
    /// A stable file kept the same bytes but its modification time moved.
    pub(super) metadata_refreshed: bool,
}

pub(super) fn merge<'limits>(
    root: &Path,
    published: Vec<FileRecord>,
    current: Vec<WalkedFile>,
    hinted: &HashSet<&RelativePath>,
    limits: &'limits IndexLimits,
    observed: &mut ObservedFiles,
    extractions: &mut extraction::Pending<'limits>,
) -> Result<Cycle, IndexError> {
    let mut published = published.into_iter().peekable();
    let mut current = current.into_iter().peekable();
    let mut cycle = Cycle {
        files: Vec::with_capacity(current.len()),
        added: Vec::new(),
        modified: Vec::new(),
        deleted: Vec::new(),
        added_hashes: Vec::new(),
        deleted_hashes: Vec::new(),
        metadata_refreshed: false,
    };
    let mut state = Merge {
        root,
        limits,
        observed,
        extractions,
        files: &mut cycle.files,
        added: &mut cycle.added,
        modified: &mut cycle.modified,
        deleted: &mut cycle.deleted,
        added_hashes: &mut cycle.added_hashes,
        deleted_hashes: &mut cycle.deleted_hashes,
        metadata_refreshed: &mut cycle.metadata_refreshed,
    };
    loop {
        match (published.peek(), current.peek()) {
            (None, None) => break,
            (Some(_), None) => state.delete(next_published(&mut published)?),
            (None, Some(_)) => state.add(next_current(&mut current)?)?,
            (Some(old), Some(now)) => match now.path.cmp(&old.path) {
                Ordering::Less => state.add(next_current(&mut current)?)?,
                Ordering::Greater => state.delete(next_published(&mut published)?),
                Ordering::Equal => {
                    let old = next_published(&mut published)?;
                    let now = next_current(&mut current)?;
                    let hinted = hinted.contains(&old.path);
                    state.same(old, now, hinted)?;
                }
            },
        }
    }
    Ok(cycle)
}

struct Merge<'limits, 'borrow> {
    root: &'borrow Path,
    limits: &'limits IndexLimits,
    observed: &'borrow mut ObservedFiles,
    extractions: &'borrow mut extraction::Pending<'limits>,
    files: &'borrow mut Vec<FileRecord>,
    added: &'borrow mut Vec<RelativePath>,
    modified: &'borrow mut Vec<RelativePath>,
    deleted: &'borrow mut Vec<RelativePath>,
    added_hashes: &'borrow mut Vec<(RelativePath, ContentHash)>,
    deleted_hashes: &'borrow mut Vec<(RelativePath, ContentHash)>,
    metadata_refreshed: &'borrow mut bool,
}

fn next_published(
    published: &mut std::iter::Peekable<impl Iterator<Item = FileRecord>>,
) -> Result<FileRecord, IndexError> {
    published.next().ok_or(IndexError::Internal)
}

fn next_current(
    current: &mut std::iter::Peekable<impl Iterator<Item = WalkedFile>>,
) -> Result<WalkedFile, IndexError> {
    current.next().ok_or(IndexError::Internal)
}

impl Merge<'_, '_> {
    fn add(&mut self, now: WalkedFile) -> Result<(), IndexError> {
        let record = read_file(self.root, now, self.limits, self.observed, self.extractions)?;
        if let Some(hash) = record.content_hash {
            self.added_hashes.push((record.path.clone(), hash));
        }
        self.added.push(record.path.clone());
        self.files.push(record);
        Ok(())
    }

    fn delete(&mut self, old: FileRecord) {
        if let Some(hash) = old.content_hash {
            self.deleted_hashes.push((old.path.clone(), hash));
        }
        self.deleted.push(old.path);
    }

    fn same(&mut self, old: FileRecord, now: WalkedFile, hinted: bool) -> Result<(), IndexError> {
        if let Some((record, changed)) =
            keep_unread(&old, &now, hinted, self.limits, self.extractions)
        {
            if changed {
                self.modified.push(record.path.clone());
            }
            self.files.push(record);
            return Ok(());
        }
        let record = read_file(self.root, now, self.limits, self.observed, self.extractions)?;
        if content_changed(&old, &record) {
            self.modified.push(record.path.clone());
            self.files.push(record);
        } else if old.file_state == FileState::Unstable && record.file_state == FileState::Unstable
        {
            self.files.push(old);
        } else {
            if record.mtime_ns != old.mtime_ns {
                *self.metadata_refreshed = true;
            }
            self.files.push(record);
        }
        Ok(())
    }
}

/// An unstable file that is still unstable has not settled, even if its size moved.
fn content_changed(old: &FileRecord, new: &FileRecord) -> bool {
    if old.file_state == FileState::Unstable && new.file_state == FileState::Unstable {
        return false;
    }
    new.file_state != old.file_state || new.content_hash != old.content_hash || new.size != old.size
}

/// A record to store without reading, or `None` when the bytes are required.
fn keep_unread(
    old: &FileRecord,
    now: &WalkedFile,
    hinted: bool,
    limits: &IndexLimits,
    extractions: &mut extraction::Pending<'_>,
) -> Option<(FileRecord, bool)> {
    if old.file_state == FileState::Unstable || should_hash(old, now, hinted) {
        return None;
    }
    if now.oversized || old.file_state == FileState::Oversized {
        if same_metadata(old, now) {
            return Some((copy_record(old), false));
        }
        let changed =
            (now.oversized && old.file_state == FileState::Oversized) || old.size != now.size;
        return Some((
            FileRecord {
                path: now.path.clone(),
                size: now.size,
                mtime_ns: now.mtime_ns,
                content_hash: None,
                file_state: FileState::Oversized,
            },
            changed,
        ));
    }
    if let Some(hash) = old.content_hash
        && let Some(language) = language_for_path(&old.path)
        && !over_extraction_limit(old.size, limits)
        && !extractions.note_unchanged(hash, language)
    {
        return None;
    }
    Some((copy_record(old), false))
}

fn should_hash(old: &FileRecord, now: &WalkedFile, hinted: bool) -> bool {
    if now.oversized || old.file_state == FileState::Oversized {
        return !now.oversized;
    }
    hinted || !same_metadata(old, now)
}

fn same_metadata(old: &FileRecord, now: &WalkedFile) -> bool {
    (old.size, old.mtime_ns) == (now.size, now.mtime_ns)
}

fn over_extraction_limit(size: u64, limits: &IndexLimits) -> bool {
    usize::try_from(size).map_or(true, |size| size > limits.extraction.max_input_bytes)
}

fn copy_record(record: &FileRecord) -> FileRecord {
    FileRecord {
        path: record.path.clone(),
        size: record.size,
        mtime_ns: record.mtime_ns,
        content_hash: record.content_hash,
        file_state: record.file_state,
    }
}

fn read_file(
    root: &Path,
    file: WalkedFile,
    limits: &IndexLimits,
    observed: &mut ObservedFiles,
    extractions: &mut extraction::Pending<'_>,
) -> Result<FileRecord, IndexError> {
    observed.record(root, file, limits, extractions)?;
    observed.files.pop().ok_or(IndexError::Internal)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::content_changed;
    use rhumbly_core::{ContentHash, RelativePath};
    use rhumbly_store::{FileRecord, FileState};

    fn record(size: u64, state: FileState, hash: Option<ContentHash>) -> FileRecord {
        FileRecord {
            path: RelativePath::new("growing.txt").expect("path"),
            size,
            mtime_ns: 1,
            content_hash: hash,
            file_state: state,
        }
    }

    #[test]
    fn an_unstable_retry_is_not_a_modification() {
        let before = record(4, FileState::Unstable, None);
        let after = record(9, FileState::Unstable, None);
        assert!(!content_changed(&before, &after));
    }

    #[test]
    fn a_file_that_settles_is_a_modification() {
        let before = record(4, FileState::Unstable, None);
        let after = record(4, FileState::Hashed, Some(ContentHash::new([1; 32])));
        assert!(content_changed(&before, &after));
    }
}
