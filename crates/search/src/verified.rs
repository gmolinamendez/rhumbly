//! Hash-verified file reads shared by every grounding path.

use crate::{Skipped, grounding::read_verified, snippet};
use rhumbly_core::{ContentHash, RelativePath};
use rhumbly_index::FileRecord;
use std::{collections::BTreeSet, collections::VecDeque, path::Path};

/// Verified files kept for reuse.
const CACHE_ENTRIES: usize = 16;
/// Total bytes of verified buffers and line tables kept for reuse.
const CACHE_BYTES: usize = 64 * 1024 * 1024;

/// A file whose bytes matched the stored digest, with its line starts.
pub(crate) struct Verified {
    pub(crate) index: usize,
    pub(crate) buffer: Vec<u8>,
    pub(crate) lines: Vec<usize>,
}

impl Verified {
    fn bytes(&self) -> usize {
        self.buffer.len() + self.lines.len() * size_of::<usize>()
    }

    pub(crate) fn position(&self, offset: usize) -> Option<(u64, u64)> {
        let line = self.lines.partition_point(|&start| start <= offset);
        let start = *self.lines.get(line.checked_sub(1)?)?;
        Some((
            u64::try_from(line).ok()?,
            u64::try_from(offset - start + 1).ok()?,
        ))
    }

    pub(crate) fn line_snippet(&self, start: usize, end: usize) -> String {
        let line = self.lines.partition_point(|&offset| offset <= start);
        let from = self.lines[line - 1].max(start.saturating_sub(snippet::SNIPPET_MAX_BYTES));
        let to = self
            .lines
            .get(line)
            .map_or(self.buffer.len(), |next| next - 1)
            .min(end.saturating_add(snippet::SNIPPET_MAX_BYTES));
        let bytes = &self.buffer[from..to];
        let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        match std::str::from_utf8(bytes) {
            Ok(text) => snippet::capped(text, start - from, end.min(to) - from).text,
            Err(_) => {
                let text = String::from_utf8_lossy(bytes);
                text[..text.floor_char_boundary(snippet::SNIPPET_MAX_BYTES)].to_owned()
            }
        }
    }
}

/// Most-recently-used verified files, bounded by entry count and total bytes.
pub(crate) struct Cache {
    entries: VecDeque<Verified>,
    max_entries: usize,
    max_bytes: usize,
}

impl Cache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            max_entries,
            max_bytes,
        }
    }

    /// Moves the file to the front and reports whether it was cached.
    fn touch(&mut self, index: usize) -> bool {
        let Some(position) = self.entries.iter().position(|entry| entry.index == index) else {
            return false;
        };
        if let Some(entry) = self.entries.remove(position) {
            self.entries.push_front(entry);
        }
        true
    }

    /// Adds a file at the front, then evicts from the back. The new file always stays.
    fn insert(&mut self, entry: Verified) {
        self.entries.push_front(entry);
        let mut bytes: usize = self.entries.iter().map(Verified::bytes).sum();
        while self.entries.len() > 1
            && (self.entries.len() > self.max_entries || bytes > self.max_bytes)
        {
            if let Some(evicted) = self.entries.pop_back() {
                bytes -= evicted.bytes();
            }
        }
    }

    pub(crate) fn current(&self) -> Option<&Verified> {
        self.entries.front()
    }
}

/// Files of one pinned generation, read on demand and checked against their stored digests.
///
/// A file whose bytes changed is stale: it is never returned again and is counted once in
/// [`VerifiedFiles::skipped`]. Recently used files are kept, bounded by entry count and bytes.
/// `R` is the workspace root and `F` the sorted file records, either borrowed or owned.
pub struct VerifiedFiles<R, F> {
    root: R,
    files: F,
    pub(crate) cache: Cache,
    stale: BTreeSet<usize>,
    /// Stale files and rejected index entries found while reading.
    pub skipped: Skipped,
}

impl<R: AsRef<Path>, F: AsRef<[FileRecord]>> VerifiedFiles<R, F> {
    /// Starts with an empty cache. `files` must be sorted by path, as published snapshots are.
    pub fn new(root: R, files: F) -> Self {
        Self {
            root,
            files,
            cache: Cache::new(CACHE_ENTRIES, CACHE_BYTES),
            stale: BTreeSet::new(),
            skipped: Skipped::default(),
        }
    }

    /// Workspace root directory used to open hash-verified files.
    pub(crate) fn root(&self) -> &Path {
        self.root.as_ref()
    }

    /// The verified bytes of `path`, or `None` when the file is unknown, was published with a
    /// different digest than `hash`, or no longer matches the index.
    pub fn bytes(&mut self, path: &RelativePath, hash: &ContentHash) -> Option<&[u8]> {
        if !self.load(path, *hash) {
            return None;
        }
        self.cache
            .current()
            .map(|verified| verified.buffer.as_slice())
    }

    /// Makes the verified file current. Returns false for stale or unknown files.
    pub(crate) fn load(&mut self, path: &RelativePath, hash: ContentHash) -> bool {
        let files = self.files.as_ref();
        let Ok(index) = files.binary_search_by(|file| file.path.cmp(path)) else {
            self.skipped.invalid_index_entries += 1;
            return false;
        };
        let file = &files[index];
        if file.content_hash != Some(hash) {
            self.skipped.invalid_index_entries += 1;
            return false;
        }
        if self.stale.contains(&index) {
            return false;
        }
        if self.cache.touch(index) {
            return true;
        }
        let mut buffer = Vec::new();
        if !read_verified(self.root.as_ref(), file, &hash, &mut buffer) {
            self.stale.insert(index);
            self.skipped.note_stale(path);
            return false;
        }
        let mut lines = vec![0];
        lines.extend(
            buffer
                .iter()
                .enumerate()
                .filter_map(|(offset, &byte)| (byte == b'\n').then_some(offset + 1)),
        );
        self.cache.insert(Verified {
            index,
            buffer,
            lines,
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(index: usize, bytes: usize) -> Verified {
        Verified {
            index,
            buffer: vec![0; bytes],
            lines: Vec::new(),
        }
    }

    fn cached(cache: &Cache) -> Vec<usize> {
        cache.entries.iter().map(|entry| entry.index).collect()
    }

    #[test]
    fn cache_evicts_least_recently_used_entries_past_the_count_bound() {
        let mut cache = Cache::new(2, usize::MAX);
        cache.insert(entry(1, 1));
        cache.insert(entry(2, 1));
        assert!(cache.touch(1));
        cache.insert(entry(3, 1));

        assert_eq!(cached(&cache), [3, 1]);
        assert!(!cache.touch(2));
    }

    #[test]
    fn cache_evicts_past_the_byte_bound_but_keeps_the_newest_file() {
        let mut cache = Cache::new(8, 10);
        cache.insert(entry(1, 6));
        cache.insert(entry(2, 6));
        assert_eq!(cached(&cache), [2]);

        cache.insert(entry(3, 100));
        assert_eq!(cached(&cache), [3]);
    }
}
