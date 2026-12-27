use std::ops::Range;
use thiserror::Error;

/// Longest line converted; bounds the per-occurrence cost of scanning a line.
const MAX_LINE_BYTES: usize = 256 * 1024;

/// Line-character offset encoding declared by a SCIP document.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PositionEncoding {
    /// Encoding was not specified on the document.
    #[default]
    Unspecified,
    /// Byte offsets within a UTF-8 line.
    Utf8,
    /// UTF-16 code units within a line.
    Utf16,
    /// Unicode scalar values within a line.
    Utf32,
    /// Unrecognized wire encoding value.
    Unknown,
}

impl PositionEncoding {
    pub(super) fn from_wire(value: u64) -> Self {
        match value {
            0 => Self::Unspecified,
            1 => Self::Utf8,
            2 => Self::Utf16,
            3 => Self::Utf32,
            _ => Self::Unknown,
        }
    }
}

/// Errors converting SCIP coordinates to canonical byte offsets.
#[derive(Debug, Error, Eq, PartialEq)]
pub enum PositionError {
    /// Coordinates are out of bounds, inverted, or split a character.
    #[error("range is out of bounds, reversed, or splits a character")]
    Invalid,
    /// Encoding is unspecified and UTF-8 / UTF-16 yield different byte offsets.
    #[error("unspecified encoding gives different UTF-8 and UTF-16 ranges")]
    Ambiguous,
}

/// Converts SCIP positions to byte offsets. Only LF separates lines.
pub fn byte_range(
    text: &str,
    range: &[u32],
    encoding: PositionEncoding,
) -> Result<Range<usize>, PositionError> {
    Positions::new(text).range(range, encoding)
}

/// Precomputed line-start table for converting SCIP coordinates in one document.
pub struct Positions<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Positions<'a> {
    /// Indexes line starts for `text`.
    pub fn new(text: &'a str) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        Self { text, starts }
    }

    /// Converts a 3- or 4-element SCIP range to a canonical byte range.
    pub fn range(
        &self,
        range: &[u32],
        encoding: PositionEncoding,
    ) -> Result<Range<usize>, PositionError> {
        let [line, start, end_line, end] = match *range {
            [line, start, end] => [line, start, line, end],
            [line, start, end_line, end] => [line, start, end_line, end],
            _ => return Err(PositionError::Invalid),
        };
        let interpret = |encoding| {
            let start = self.offset(line as usize, start as usize, encoding)?;
            let end = self.offset(end_line as usize, end as usize, encoding)?;
            (start <= end)
                .then_some(start..end)
                .ok_or(PositionError::Invalid)
        };
        if encoding == PositionEncoding::Unspecified {
            let utf8 = interpret(PositionEncoding::Utf8);
            let utf16 = interpret(PositionEncoding::Utf16);
            if utf8 != utf16 {
                return Err(PositionError::Ambiguous);
            }
            return utf8;
        }
        interpret(encoding)
    }

    fn offset(
        &self,
        line: usize,
        column: usize,
        encoding: PositionEncoding,
    ) -> Result<usize, PositionError> {
        let start = *self.starts.get(line).ok_or(PositionError::Invalid)?;
        let end = self
            .starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1);
        let line = &self.text[start..end];
        if line.len() > MAX_LINE_BYTES {
            return Err(PositionError::Invalid);
        }
        let offset = match encoding {
            PositionEncoding::Utf8 => line.is_char_boundary(column).then_some(column),
            PositionEncoding::Utf16 => character_offset(line, column, char::len_utf16),
            PositionEncoding::Utf32 => character_offset(line, column, |_| 1),
            _ => None,
        };
        offset
            .map(|offset| start + offset)
            .ok_or(PositionError::Invalid)
    }
}

fn character_offset(line: &str, column: usize, width: impl Fn(char) -> usize) -> Option<usize> {
    let mut remaining = column;
    for (offset, character) in line.char_indices() {
        if remaining == 0 {
            return Some(offset);
        }
        remaining = remaining.checked_sub(width(character))?;
    }
    (remaining == 0).then_some(line.len())
}
