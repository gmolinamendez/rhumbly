use rhumbly_core::ByteRange;
use std::ops::Range;

/// Maps changed lines to half-open byte ranges, retaining newline bytes in each token.
pub fn line_hunks(
    before: &[u8],
    after: &[u8],
) -> impl Iterator<Item = Option<(ByteRange, ByteRange)>> {
    use gix::diff::blob::{Algorithm, Diff, InternedInput};
    let before_starts = line_boundaries(before);
    let after_starts = line_boundaries(after);
    let input = InternedInput::new(before, after);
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
