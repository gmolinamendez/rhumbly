use crate::Snippet;

/// Maximum snippet size in bytes.
pub(crate) const SNIPPET_MAX_BYTES: usize = 400;

/// Caps `line` at the maximum size on char boundaries, keeping the match inside when it fits.
/// `start..end` is the match within `line`.
pub(crate) fn capped(line: &str, start: usize, end: usize) -> Snippet {
    if line.len() <= SNIPPET_MAX_BYTES {
        return Snippet {
            text: line.to_owned(),
            truncated: false,
        };
    }
    let center = start + (end - start) / 2;
    let mut from = center.saturating_sub(SNIPPET_MAX_BYTES / 2).min(start);
    let mut to = (from + SNIPPET_MAX_BYTES).min(line.len());
    while !line.is_char_boundary(from) {
        from += 1;
    }
    while !line.is_char_boundary(to) {
        to -= 1;
    }
    Snippet {
        text: line[from..to].to_owned(),
        truncated: true,
    }
}

/// The longest prefix of `text` on a character boundary whose escaped length fits `budget`,
/// and that length.
pub fn prefix_within(text: &str, budget: usize) -> (&str, usize) {
    let mut used = 0;
    for (offset, character) in text.char_indices() {
        let width = crate::calls::output_len(&text[offset..offset + character.len_utf8()]);
        if used + width > budget {
            return (&text[..offset], used);
        }
        used += width;
    }
    (text, used)
}
