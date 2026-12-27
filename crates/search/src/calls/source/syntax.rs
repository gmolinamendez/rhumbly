//! Declaration facts read from verified source when the index does not record them.
//! Every answer errs toward the less specific reading: an unreadable or stale file reports
//! the property that disables narrowing.

use super::Grounder;
use rhumbly_store::CallDefinition;

impl Grounder<'_> {
    /// Whether the definition's file may import static members, which makes an unqualified
    /// C# call resolvable outside the enclosing types.
    pub(in crate::calls) fn imports_static_members(&mut self, definition: &CallDefinition) -> bool {
        let symbol = &definition.symbol;
        if !self.files.load(&symbol.path, symbol.file_hash) {
            return true;
        }
        self.files
            .cache
            .current()
            .is_none_or(|file| has_using_static(&file.buffer))
    }

    /// Whether a type declaration may leave members to its subclasses or users: anything but a
    /// plain class whose modifiers do not include `abstract`.
    pub(in crate::calls) fn is_open_declaration(&mut self, definition: &CallDefinition) -> bool {
        let symbol = &definition.symbol;
        let (Some(range), Some(name_range)) = (symbol.range, symbol.name_range) else {
            return true;
        };
        if symbol.kind != rhumbly_core::SymbolKind::Class
            || !self.files.load(&symbol.path, symbol.file_hash)
        {
            return true;
        }
        let (Ok(start), Ok(end)) = (
            usize::try_from(range.start()),
            usize::try_from(name_range.start()),
        ) else {
            return true;
        };
        self.files
            .cache
            .current()
            .and_then(|file| file.buffer.get(start..end))
            .is_none_or(|prefix| {
                prefix
                    .to_ascii_lowercase()
                    .windows(b"abstract".len())
                    .any(|window| window == b"abstract")
            })
    }
}

/// A `using` keyword followed by whitespace and `static`. Matches in comments and strings only
/// make the answer more cautious.
fn has_using_static(source: &[u8]) -> bool {
    let mut rest = source;
    while let Some(index) = rest.windows(5).position(|window| window == b"using") {
        let after = &rest[index + 5..];
        let trimmed = after.trim_ascii_start();
        if trimmed.len() < after.len() && trimmed.starts_with(b"static") {
            return true;
        }
        rest = after;
    }
    false
}
