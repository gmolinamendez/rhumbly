use super::lf_line_endings;
use rhumbly_core::ByteRange;
use std::{borrow::Cow, ops::Range};

/// Maps changed lines to half-open byte ranges, retaining newline bytes in each token.
/// With `crlf_checkout`, CRLF in `after` does not differ from LF. Ranges stay in `after`.
pub fn line_hunks(
    before: &[u8],
    after: &[u8],
    crlf_checkout: bool,
) -> impl Iterator<Item = Option<(ByteRange, ByteRange)>> {
    use gix::diff::blob::{Algorithm, Diff, InternedInput};
    let before_starts = line_boundaries(before);
    let after_starts = line_boundaries(after);
    // The conversion keeps every line, so line numbers match the real bytes.
    let compared = if crlf_checkout {
        lf_line_endings(after)
    } else {
        Cow::Borrowed(after)
    };
    let input = InternedInput::new(before, compared.as_ref());
    let diff = Diff::compute(Algorithm::Histogram, &input);
    diff.hunks()
        .map(|hunk| {
            Some((
                range(&before_starts, hunk.before)?,
                range(&after_starts, hunk.after)?,
            ))
        })
        .collect::<Vec<_>>()
        .into_iter()
}

fn line_boundaries(bytes: &[u8]) -> Vec<u64> {
    std::iter::once(0)
        .chain(
            bytes
                .split_inclusive(|&byte| byte == b'\n')
                .scan(0, |offset, line| {
                    *offset += line.len() as u64;
                    Some(*offset)
                }),
        )
        .collect()
}

fn range(starts: &[u64], lines: Range<u32>) -> Option<ByteRange> {
    ByteRange::new(
        *starts.get(lines.start as usize)?,
        *starts.get(lines.end as usize)?,
    )
    .ok()
}
