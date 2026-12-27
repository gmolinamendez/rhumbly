//! Pure geometry of units over verified file bytes: definitions, windows and file heads.

use crate::{ItemSymbol, UnitKind, View};
use rhumbly_core::{ByteRange, SymbolKind};
use std::ops::Range;

/// Definitions larger than this show only their signature.
pub(crate) const FULL_VIEW_MAX: usize = 2_000;
/// Longest signature view in bytes.
pub(crate) const SIGNATURE_MAX: usize = 400;
/// Lines of context on each side of a window anchor.
const WINDOW_CONTEXT_LINES: usize = 3;
/// Largest window in bytes.
pub(crate) const WINDOW_MAX: usize = 2_000;
/// Files up to this size are shown whole.
const WHOLE_FILE_MAX: usize = 4_096;
/// Lines of a larger file shown from its start.
const FILE_HEAD_LINES: usize = 40;
/// Largest file head in bytes.
const FILE_HEAD_MAX: usize = 4_096;

/// Where a unit lives and what is shown of it.
#[derive(Clone, Debug)]
pub(crate) struct Shape {
    /// Whole unit, named by the handle.
    pub(crate) range: ByteRange,
    /// Bytes shown; equals `range` except for signature views.
    pub(crate) emit: ByteRange,
    pub(crate) view: View,
    pub(crate) kind: UnitKind,
    pub(crate) symbol: Option<ItemSymbol>,
}

/// Line start offsets of one file.
pub(crate) struct Lines {
    starts: Vec<usize>,
    len: usize,
}

impl Lines {
    pub(crate) fn new(bytes: &[u8]) -> Self {
        let mut starts = vec![0];
        starts.extend(
            bytes
                .iter()
                .enumerate()
                .filter_map(|(offset, &byte)| (byte == b'\n').then_some(offset + 1)),
        );
        Self {
            starts,
            len: bytes.len(),
        }
    }

    fn line_of(&self, offset: usize) -> usize {
        self.starts.partition_point(|&start| start <= offset) - 1
    }

    /// Start of `line`, and its end without the line terminator.
    fn span(&self, line: usize) -> (usize, usize) {
        let start = self.starts[line];
        let end = self.starts.get(line + 1).map_or(self.len, |next| next - 1);
        (start, end.max(start))
    }
}

fn range(start: usize, end: usize) -> Option<ByteRange> {
    ByteRange::new(u64::try_from(start).ok()?, u64::try_from(end).ok()?).ok()
}

fn text(bytes: &[u8], start: usize, end: usize) -> Option<&str> {
    std::str::from_utf8(bytes.get(start..end)?).ok()
}

/// A definition shown whole when small, otherwise by its signature.
pub(crate) fn definition(
    bytes: &[u8],
    unit: ByteRange,
    kind: SymbolKind,
    qualified_name: &str,
) -> Option<Shape> {
    let (start, end) = (
        usize::try_from(unit.start()).ok()?,
        usize::try_from(unit.end()).ok()?,
    );
    let body = text(bytes, start, end)?;
    let (emit, view) = if body.len() <= FULL_VIEW_MAX {
        (unit, View::Full)
    } else {
        (signature_range(bytes, unit)?, View::Signature)
    };
    Some(Shape {
        range: unit,
        emit,
        view,
        kind: UnitKind::Definition,
        symbol: Some(ItemSymbol {
            kind,
            qualified_name: qualified_name.to_owned(),
        }),
    })
}

/// The signature of the definition at `unit`: its leading bytes up to the opening brace.
pub(crate) fn signature_range(bytes: &[u8], unit: ByteRange) -> Option<ByteRange> {
    let start = usize::try_from(unit.start()).ok()?;
    let body = text(bytes, start, usize::try_from(unit.end()).ok()?)?;
    range(start, start + signature_len(body))
}

/// Bytes of `body` up to and including the opening brace, at most [`SIGNATURE_MAX`]. Without
/// a brace in that prefix, the prefix is cut at its last line break.
fn signature_len(body: &str) -> usize {
    let head = &body[..body.floor_char_boundary(SIGNATURE_MAX)];
    match head.find('{') {
        Some(brace) => brace + 1,
        None => head
            .rfind('\n')
            .filter(|&end| end > 0)
            .unwrap_or(head.len()),
    }
}

/// A line window around the match at `anchor`, labeled with the definition that encloses it,
/// if any. The window always contains the start of the match. On a line longer than the
/// window bound it is centered on the match.
pub(crate) fn window(
    bytes: &[u8],
    lines: &Lines,
    anchor: Range<usize>,
    enclosing: Option<ItemSymbol>,
) -> Option<Shape> {
    let line = lines.line_of(anchor.start);
    let (mut start, mut end) = (0, 0);
    for context in (0..=WINDOW_CONTEXT_LINES).rev() {
        start = lines.span(line.saturating_sub(context)).0;
        end = lines.span((line + context).min(lines.starts.len() - 1)).1;
        if end - start <= WINDOW_MAX {
            break;
        }
    }
    if end - start > WINDOW_MAX {
        let from = anchor.start.saturating_sub(WINDOW_MAX / 2).max(start);
        end = (from + WINDOW_MAX).min(end);
        start = end.saturating_sub(WINDOW_MAX).max(start);
    }
    let continuation = |offset: usize| bytes.get(offset).is_some_and(|byte| byte & 0xC0 == 0x80);
    while start < anchor.start && continuation(start) {
        start += 1;
    }
    while end > start && continuation(end) {
        end -= 1;
    }
    text(bytes, start, end)?;
    let unit = range(start, end).filter(|unit| !unit.is_empty())?;
    Some(Shape {
        range: unit,
        emit: unit,
        view: View::Window,
        kind: UnitKind::Window,
        symbol: enclosing,
    })
}

/// A small file whole, or the first lines of a larger one. Binary files have no shape.
pub(crate) fn file(bytes: &[u8], lines: &Lines) -> Option<Shape> {
    if bytes.is_empty() || bytes.contains(&0) {
        return None;
    }
    let (end, view) = if bytes.len() <= WHOLE_FILE_MAX {
        (bytes.len(), View::Full)
    } else {
        let head = lines
            .span((FILE_HEAD_LINES - 1).min(lines.starts.len() - 1))
            .1;
        let capped = head.min(FILE_HEAD_MAX);
        let end = bytes[..capped]
            .iter()
            .rposition(|&byte| byte == b'\n')
            .filter(|&newline| newline > 0 && capped < head)
            .unwrap_or(capped);
        (end, View::FileHead)
    };
    let end = (0..=end)
        .rev()
        .find(|&candidate| text(bytes, 0, candidate).is_some())?;
    let unit = range(0, end).filter(|unit| !unit.is_empty())?;
    Some(Shape {
        range: unit,
        emit: unit,
        view,
        kind: UnitKind::File,
        symbol: None,
    })
}

#[cfg(test)]
mod tests;
