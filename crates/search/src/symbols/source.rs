use super::{DefinitionSource, SymbolHit, SymbolProvenance};
use crate::{BudgetFormat, Skipped, grounding::read_verified, snippet::SNIPPET_MAX_BYTES};
use rhumbly_core::{
    Certainty, RelativePath, Revision, SymbolKind, language_for_path, rust_impl_name,
};
use rhumbly_index::FileRecord;
use rhumbly_store::SymbolCandidate;
use std::{collections::BTreeMap, path::Path};

pub(super) struct Grounder<'a> {
    root: &'a Path,
    files: &'a [FileRecord],
    candidates: &'a [SymbolCandidate],
    revision: Option<&'a Revision>,
    pending: BTreeMap<&'a RelativePath, Vec<usize>>,
    // Outer None means unread or stale. Inner None means the row failed validation.
    grounded: Vec<Option<Option<SymbolHit>>>,
    buffer: Vec<u8>,
    pub(super) text: DefinitionText,
    pub(super) skipped: Skipped,
}

impl<'a> Grounder<'a> {
    pub(super) fn new(
        root: &'a Path,
        files: &'a [FileRecord],
        candidates: &'a [SymbolCandidate],
        revision: Option<&'a Revision>,
    ) -> Self {
        let mut pending = BTreeMap::<_, Vec<_>>::new();
        for (index, candidate) in candidates.iter().enumerate() {
            pending.entry(&candidate.path).or_default().push(index);
        }
        Self {
            root,
            files,
            candidates,
            revision,
            pending,
            grounded: (0..candidates.len()).map(|_| None).collect(),
            buffer: Vec::new(),
            text: DefinitionText::Omitted,
            skipped: Skipped::default(),
        }
    }

    pub(super) fn from_verified(
        candidates: &[SymbolCandidate],
        bytes: &[u8],
        revision: Option<&Revision>,
    ) -> (Vec<Option<SymbolHit>>, usize) {
        let mut order: Vec<_> = (0..candidates.len()).collect();
        order
            .sort_unstable_by_key(|&index| candidates[index].name_range.map(|range| range.start()));
        let mut position = Position::default();
        let mut hits = vec![None; candidates.len()];
        let mut invalid = 0;
        for index in order {
            hits[index] = hit(
                &candidates[index],
                bytes,
                |offset| position.at(bytes, offset),
                revision,
            );
            invalid += usize::from(hits[index].is_none());
        }
        (hits, invalid)
    }

    pub(super) fn hit(&mut self, index: usize) -> Option<SymbolHit> {
        let path = &self.candidates[index].path;
        if let Some(group) = self.pending.remove(path) {
            self.verify(path, group);
        }
        match self.grounded[index].take()? {
            Some(hit) => Some(hit),
            None => {
                self.skipped.invalid_index_entries += 1;
                None
            }
        }
    }

    fn verify(&mut self, path: &RelativePath, mut group: Vec<usize>) {
        let file = self
            .files
            .binary_search_by(|file| file.path.cmp(path))
            .ok()
            .map(|index| &self.files[index]);
        let Some((file, hash)) = file.and_then(|file| file.content_hash.map(|hash| (file, hash)))
        else {
            for index in group {
                self.grounded[index] = Some(None);
            }
            return;
        };
        if !read_verified(self.root, file, &hash, &mut self.buffer) {
            self.skipped.note_stale(path);
            return;
        }

        // Derive all candidate snippets from the verified bytes while the file is
        // in memory. Later ranks reuse these bounded results, never reread the path.
        group.sort_unstable_by_key(|&index| {
            self.candidates[index].name_range.map(|range| range.start())
        });
        let mut position = Position::default();
        for index in group {
            let candidate = &self.candidates[index];
            let mut grounded = if candidate.file_hash == hash {
                hit(
                    candidate,
                    &self.buffer,
                    |offset| position.at(&self.buffer, offset),
                    self.revision,
                )
            } else {
                None
            };
            if let Some(hit) = &mut grounded {
                self.text.attach(hit, &self.buffer);
            }
            self.grounded[index] = Some(grounded);
        }
    }
}

/// Source text to attach to each definition.
#[derive(Clone, Copy)]
pub(super) enum DefinitionText {
    Omitted,
    Snippet,
    /// Up to `budget` bytes of whole lines, as charged in `format`.
    Source {
        format: BudgetFormat,
        budget: usize,
    },
}

impl DefinitionText {
    fn attach(self, hit: &mut SymbolHit, file: &[u8]) {
        match self {
            Self::Omitted => {}
            Self::Snippet => hit.snippet = definition_snippet(hit.byte_range, file),
            Self::Source { format, budget } => {
                let name = (hit.name_range.start(), hit.line);
                hit.source = DefinitionSource::read(hit.byte_range, name, file);
                if let Some(source) = &mut hit.source {
                    source.cut_to(format, budget);
                }
            }
        }
    }
}

pub(crate) fn hit(
    candidate: &SymbolCandidate,
    source: &[u8],
    position: impl FnOnce(usize) -> Option<(u64, u64)>,
    revision: Option<&Revision>,
) -> Option<SymbolHit> {
    let range = candidate.range?;
    let name_range = candidate.name_range?;
    let name_start = usize::try_from(name_range.start()).ok()?;
    let name_end = usize::try_from(name_range.end()).ok()?;
    let start = usize::try_from(range.start()).ok()?;
    let end = usize::try_from(range.end()).ok()?;
    if range.is_empty()
        || name_range.is_empty()
        || start > name_start
        || name_end > end
        || !name_matches(candidate, source.get(name_start..name_end)?)
    {
        return None;
    }
    let definition = source.get(start..end)?;
    let (line, column) = position(name_start)?;
    let qualified_name = match &candidate.container {
        Some(container) => format!("{container}.{}", candidate.name),
        None => candidate.name.clone(),
    };
    Some(SymbolHit {
        path: candidate.path.clone(),
        kind: candidate.kind,
        name: candidate.name.clone(),
        qualified_name,
        language: language_for_path(&candidate.path)?,
        line,
        column,
        byte_range: range,
        name_range,
        signature: signature(definition),
        snippet: None,
        source: None,
        provenance: SymbolProvenance {
            revision: revision.cloned(),
            file_hash: candidate.file_hash,
            extractor: candidate.extractor.clone(),
            certainty: Certainty::Explicit,
        },
    })
}

fn name_matches(candidate: &SymbolCandidate, anchored: &[u8]) -> bool {
    anchored == candidate.name.as_bytes()
        || (candidate.kind == SymbolKind::Impl
            && candidate.language == "rust"
            && std::str::from_utf8(anchored)
                .is_ok_and(|text| rust_impl_name(text) == candidate.name))
}

#[derive(Default)]
struct Position {
    offset: usize,
    line: u64,
    line_start: usize,
}

impl Position {
    fn at(&mut self, source: &[u8], offset: usize) -> Option<(u64, u64)> {
        let bytes = source.get(self.offset..offset)?;
        for (index, byte) in bytes.iter().enumerate() {
            if *byte == b'\n' {
                self.line += 1;
                self.line_start = self.offset + index + 1;
            }
        }
        self.offset = offset;
        let column = u64::try_from(offset - self.line_start).ok()?;
        Some((self.line + 1, column + 1))
    }
}

fn signature(definition: &[u8]) -> String {
    // Look ahead enough bytes to distinguish a cutoff from an invalid UTF-8 character.
    let prefix = &definition[..definition.len().min(SNIPPET_MAX_BYTES + 3)];
    let line = prefix
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    let text = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line));
    text[..text.floor_char_boundary(SNIPPET_MAX_BYTES)].to_owned()
}

fn definition_snippet(range: rhumbly_core::ByteRange, source: &[u8]) -> Option<crate::Snippet> {
    let start = usize::try_from(range.start()).ok()?;
    let end = usize::try_from(range.end()).ok()?;
    let definition = source.get(start..end)?;
    let prefix = &definition[..definition.len().min(SNIPPET_MAX_BYTES + 3)];
    let text = match std::str::from_utf8(prefix) {
        Ok(text) => text,
        Err(error) if error.error_len().is_none() && prefix.len() < definition.len() => {
            std::str::from_utf8(&prefix[..error.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    let (shown, _) = crate::prefix_within(text, SNIPPET_MAX_BYTES);
    Some(crate::Snippet {
        text: shown.to_owned(),
        truncated: shown.len() < definition.len(),
    })
}
