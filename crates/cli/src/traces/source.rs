//! Per-file source facts reused by every span mapped to the same file.

use rhumbly_core::{ContentHash, RelativePath};
use rhumbly_workspace::{Workspace, open_regular_file};
use std::{collections::BTreeMap, io::Read};

pub(super) const MAX_SOURCE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_MAPPING_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

/// Reads, hashes and line-indexes each source file at most once.
#[derive(Default)]
pub(super) struct SourceCache {
    files: BTreeMap<RelativePath, Option<SourceFile>>,
    total_bytes: u64,
}

impl SourceCache {
    /// Returns `None` when the file is missing or exceeds a read limit.
    pub(super) fn get(
        &mut self,
        workspace: &Workspace,
        path: &RelativePath,
    ) -> anyhow::Result<Option<&SourceFile>> {
        if !self.files.contains_key(path) {
            let file = self.read(workspace, path)?;
            self.files.insert(path.clone(), file);
        }
        Ok(self.files.get(path).and_then(Option::as_ref))
    }

    fn read(
        &mut self,
        workspace: &Workspace,
        path: &RelativePath,
    ) -> anyhow::Result<Option<SourceFile>> {
        let Some(file) = open_regular_file(&workspace.root, path)? else {
            return Ok(None);
        };
        let size = file.metadata()?.len();
        if size > MAX_SOURCE_BYTES
            || self.total_bytes.saturating_add(size) > MAX_MAPPING_SOURCE_BYTES
        {
            return Ok(None);
        }
        self.total_bytes = self.total_bytes.saturating_add(size);
        let mut bytes = Vec::new();
        file.take(MAX_SOURCE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SOURCE_BYTES {
            return Ok(None);
        }
        Ok(Some(SourceFile::new(&bytes)))
    }
}

/// Hash, length and line offsets of one source file; its bytes are not retained.
pub(super) struct SourceFile {
    pub(super) hash: ContentHash,
    length: u64,
    line_starts: Vec<u64>,
}

impl SourceFile {
    fn new(bytes: &[u8]) -> Self {
        let length = bytes.len() as u64;
        let line_starts = std::iter::once(0)
            .chain(
                bytes
                    .iter()
                    .zip(1_u64..)
                    .filter_map(|(byte, next)| (*byte == b'\n').then_some(next)),
            )
            .filter(|start| *start < length)
            .collect();
        Self {
            hash: ContentHash::new(*blake3::hash(bytes).as_bytes()),
            length,
            line_starts,
        }
    }

    /// Resolves an explicit byte range, or the first byte of a one-based line.
    pub(super) fn location(
        &self,
        line: Option<u32>,
        byte_range: Option<(u64, u64)>,
    ) -> Option<(u64, u64)> {
        if byte_range.is_some() {
            return self.checked_range(byte_range);
        }
        let index = usize::try_from(line?.checked_sub(1)?).ok()?;
        self.line_starts
            .get(index)
            .map(|start| (*start, *start + 1))
    }

    pub(super) fn checked_range(&self, range: Option<(u64, u64)>) -> Option<(u64, u64)> {
        range.filter(|(start, end)| end > start && *end <= self.length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_ranges_must_fit_the_source() {
        let source = SourceFile::new(b"abcd");
        assert_eq!(source.location(None, Some((1, 3))), Some((1, 3)));
        assert_eq!(source.location(None, Some((1, 5))), None);
        assert_eq!(source.location(None, Some((3, 3))), None);
    }

    #[test]
    fn lines_resolve_to_their_first_byte() {
        let source = SourceFile::new(b"ab\n\ncd\n");
        assert_eq!(source.location(Some(1), None), Some((0, 1)));
        assert_eq!(source.location(Some(2), None), Some((3, 4)));
        assert_eq!(source.location(Some(3), None), Some((4, 5)));
        assert_eq!(source.location(Some(4), None), None);
        assert_eq!(SourceFile::new(b"").location(Some(1), None), None);
    }
}
