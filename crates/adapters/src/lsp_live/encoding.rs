//! UTF-16 LSP position/range conversion to and from canonical UTF-8 byte offsets.

use rhumbly_core::ByteRange;
use serde::{Deserialize, Serialize};

/// Zero-based LSP line and UTF-16 code unit offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LspPosition {
    /// Zero-based line index (`\r\n`, `\n`, or `\r` terminated).
    pub line: u32,
    /// Zero-based UTF-16 code unit offset within `line`.
    pub character: u32,
}

/// Zero-based half-open LSP range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspRange {
    /// Inclusive start position.
    pub start: LspPosition,
    /// Exclusive end position.
    pub end: LspPosition,
}

/// Converts a canonical UTF-8 byte offset in `source` into an LSP UTF-16 [`LspPosition`].
///
/// Returns `None` if `byte_offset` is out of bounds, is not a UTF-8 character boundary,
/// splits a `\r\n` line terminator, or overflows `u32`.
pub fn byte_offset_to_utf16_position(source: &str, byte_offset: usize) -> Option<LspPosition> {
    if byte_offset > source.len() || !source.is_char_boundary(byte_offset) {
        return None;
    }
    let bytes = source.as_bytes();
    if byte_offset > 0
        && bytes.get(byte_offset - 1) == Some(&b'\r')
        && bytes.get(byte_offset) == Some(&b'\n')
    {
        return None;
    }

    let mut iter = source[..byte_offset].chars().peekable();
    let mut line: u32 = 0;
    let mut character: u32 = 0;

    while let Some(ch) = iter.next() {
        if ch == '\r' {
            if iter.peek() == Some(&'\n') {
                iter.next();
            }
            line = line.checked_add(1)?;
            character = 0;
        } else if ch == '\n' {
            line = line.checked_add(1)?;
            character = 0;
        } else {
            let units = u32::try_from(ch.len_utf16()).ok()?;
            character = character.checked_add(units)?;
        }
    }

    Some(LspPosition { line, character })
}

/// Converts an LSP UTF-16 [`LspPosition`] in `source` into a canonical UTF-8 byte offset.
///
/// A `pos.character` past the end of the line means the end of the line, as the LSP
/// specification requires. Returns `None` if `pos.line` exceeds the line count or
/// `pos.character` splits a UTF-16 surrogate pair.
pub fn utf16_position_to_byte_offset(source: &str, pos: LspPosition) -> Option<usize> {
    let mut iter = source.char_indices().peekable();
    advance_to_line(&mut iter, pos.line)?;
    advance_in_line(&mut iter, pos.character)?;
    Some(iter.peek().map_or(source.len(), |&(idx, _)| idx))
}

/// Converts a half-open [`LspRange`] in `source` into a canonical [`ByteRange`].
pub fn lsp_range_to_byte_range(source: &str, range: LspRange) -> Option<ByteRange> {
    let start = utf16_position_to_byte_offset(source, range.start)?;
    let end = utf16_position_to_byte_offset(source, range.end)?;
    let start = u64::try_from(start).ok()?;
    let end = u64::try_from(end).ok()?;
    ByteRange::new(start, end).ok()
}

fn advance_to_line(
    iter: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    target_line: u32,
) -> Option<()> {
    let mut line: u32 = 0;
    while line < target_line {
        let (_, ch) = iter.next()?;
        if ch == '\r' {
            if matches!(iter.peek(), Some(&(_, '\n'))) {
                iter.next();
            }
            line = line.checked_add(1)?;
        } else if ch == '\n' {
            line = line.checked_add(1)?;
        }
    }
    Some(())
}

fn advance_in_line(
    iter: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    target_character: u32,
) -> Option<()> {
    let mut character: u32 = 0;
    while character < target_character {
        let Some((_, ch)) = iter.next_if(|&(_, ch)| ch != '\r' && ch != '\n') else {
            break;
        };
        let units = u32::try_from(ch.len_utf16()).ok()?;
        character = character.checked_add(units)?;
        if character > target_character {
            return None;
        }
    }
    Some(())
}
