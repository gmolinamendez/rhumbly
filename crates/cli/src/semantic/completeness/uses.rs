//! Lines that keep the old name although the preview does not edit them there.

use super::names::Needle;
use rhumbly_core::{Certainty, RelativePath};
use serde::Serialize;

const MAX_ENTRIES: usize = 100;
const MAX_TEXT_CHARACTERS: usize = 160;
const EXTRACTOR: &str = "rhumbly.rename.names/1";

/// The byte range `start..end` of a proposed edit or of a use.
#[derive(Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    /// An insertion at either end of a use changes that use as well.
    fn touches(self, used: Self) -> bool {
        if self.start == self.end {
            used.start <= self.start && self.start <= used.end
        } else {
            self.start < used.end && used.start < self.end
        }
    }
}

#[derive(Serialize)]
struct PossibleUse {
    path: RelativePath,
    line: usize,
    byte_range: Span,
    file_hash: String,
    extractor: &'static str,
    certainty: Certainty,
    /// Display excerpt, removed from structured output.
    text: String,
}

/// Counts every use and keeps the first ones.
#[derive(Default, Serialize)]
pub(super) struct PossibleUses {
    #[serde(rename = "possible_uses")]
    entries: Vec<PossibleUse>,
    #[serde(rename = "possible_uses_total")]
    total: usize,
    /// Lines of edited files that keep the name. Only the compact warning shows it.
    pub(super) edited_lines: usize,
}

/// Where the scan of one file stands.
struct Position {
    offset: usize,
    line: usize,
    line_start: usize,
}

impl Position {
    fn advance(&mut self, bytes: &[u8], offset: usize) {
        for (index, byte) in bytes[self.offset..offset].iter().enumerate() {
            if *byte == b'\n' {
                self.line += 1;
                self.line_start = self.offset + index + 1;
            }
        }
        self.offset = offset;
    }
}

impl PossibleUses {
    /// Records the uses in one file that no edit touches, and says whether there are any.
    /// `edits` is sorted and does not overlap; it is empty for a file without edits.
    pub(super) fn add_file(
        &mut self,
        path: &RelativePath,
        bytes: &[u8],
        needle: &Needle,
        edits: &[Span],
    ) -> bool {
        let before = self.total;
        let mut position = Position {
            offset: 0,
            line: 1,
            line_start: 0,
        };
        let mut file_hash = None;
        let mut edited_line = None;
        needle.find(bytes, |start| {
            let used = Span {
                start,
                end: start + needle.len(),
            };
            if is_edited(edits, used) {
                return;
            }
            position.advance(bytes, start);
            self.total += 1;
            if !edits.is_empty() && edited_line.replace(position.line) != Some(position.line) {
                self.edited_lines += 1;
            }
            if self.entries.len() < MAX_ENTRIES {
                let hash =
                    file_hash.get_or_insert_with(|| blake3::hash(bytes).to_hex().to_string());
                self.keep(path, bytes, &position, used, hash);
            }
        });
        self.total > before
    }

    fn keep(
        &mut self,
        path: &RelativePath,
        bytes: &[u8],
        position: &Position,
        used: Span,
        file_hash: &str,
    ) {
        self.entries.push(PossibleUse {
            path: path.clone(),
            line: position.line,
            byte_range: used,
            file_hash: file_hash.to_owned(),
            extractor: EXTRACTOR,
            certainty: Certainty::Candidate,
            text: excerpt(&bytes[position.line_start..]),
        });
    }
}

fn is_edited(edits: &[Span], used: Span) -> bool {
    let after = edits.partition_point(|edit| edit.start <= used.end);
    edits[..after]
        .iter()
        .rev()
        .take_while(|edit| edit.end >= used.start)
        .any(|edit| edit.touches(used))
}

/// The first line of `rest`, trimmed and cut to the display limit.
fn excerpt(rest: &[u8]) -> String {
    let rest = rest.trim_ascii_start();
    // A character has at most four bytes, so a long line is not converted as a whole.
    let bounded = &rest[..rest.len().min(MAX_TEXT_CHARACTERS * 4)];
    let line = bounded
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    let text: String = String::from_utf8_lossy(line)
        .chars()
        .take(MAX_TEXT_CHARACTERS)
        .collect();
    text.trim_end().to_owned()
}
