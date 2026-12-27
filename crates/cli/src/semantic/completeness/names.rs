//! Whole-identifier matching for the languages that one server renames together.

use rhumbly_core::{Language, RelativePath};
use std::{borrow::Cow, path::Path};

/// Languages that share one server and can use each other's names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LanguageGroup {
    Script,
    Other(Option<Language>),
}

impl LanguageGroup {
    pub(super) fn of(path: &RelativePath) -> Self {
        match Language::for_path(path) {
            Some(Language::TypeScript | Language::JavaScript) => Self::Script,
            language => Self::Other(language),
        }
    }

    /// Whether a use in `path` would need the rename. Templates count: servers skip them.
    pub(super) fn covers(self, path: &RelativePath) -> bool {
        if Self::of(path) == self {
            return true;
        }
        let extension = Path::new(path.as_str()).extension();
        let templates: &[&str] = match self {
            Self::Script => &["vue", "svelte", "astro"],
            Self::Other(Some(Language::CSharp)) => &["cshtml", "razor"],
            Self::Other(_) => &[],
        };
        extension.is_some_and(|extension| {
            templates
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
    }

    fn is_name_character(self, character: char) -> bool {
        character.is_alphanumeric()
            || character == '_'
            || (character == '$' && self == Self::Script)
    }
}

/// The name to search for, and which of its spellings count as a use.
pub(super) struct Needle {
    name: String,
    group: LanguageGroup,
    /// A PHP function or method, which `$name` (a variable) does not use.
    php_function: bool,
}

impl Needle {
    /// The identifier that contains `offset` or ends there.
    pub(super) fn at(source: &str, offset: usize, group: LanguageGroup) -> Option<Self> {
        let (before, after) = source.split_at_checked(offset)?;
        let outside = |character| !group.is_name_character(character);
        let start = before
            .char_indices()
            .rev()
            .find(|(_, character)| outside(*character))
            .map_or(0, |(index, character)| index + character.len_utf8());
        let end = offset + after.find(outside).unwrap_or(after.len());
        let name = source.get(start..end).filter(|name| !name.is_empty())?;
        // A method after `->`, `?->` or `::` has the same shape: no `$` and then `(`.
        let php_function = group == LanguageGroup::Other(Some(Language::Php))
            && !source[..start].ends_with('$')
            && source[end..].trim_start().starts_with('(');
        Some(Self {
            name: if group == LanguageGroup::Other(Some(Language::Php)) {
                name.to_ascii_lowercase()
            } else {
                name.to_owned()
            },
            group,
            php_function,
        })
    }

    /// The length of each use in bytes.
    pub(super) fn len(&self) -> usize {
        self.name.len()
    }

    /// Calls `found` with the byte offset of each use as a whole identifier, in file order.
    pub(super) fn find(&self, bytes: &[u8], mut found: impl FnMut(usize)) {
        // PHP ignores the case of function, method and class names. ASCII folding keeps offsets.
        let folded = if self.group == LanguageGroup::Other(Some(Language::Php)) {
            Cow::Owned(bytes.to_ascii_lowercase())
        } else {
            Cow::Borrowed(bytes)
        };
        let mut chunk_start = 0;
        for chunk in folded.utf8_chunks() {
            let text = chunk.valid();
            for (start, _) in text.match_indices(&self.name) {
                if self.is_use(text, start) {
                    found(chunk_start + start);
                }
            }
            chunk_start += text.len() + chunk.invalid().len();
        }
    }

    fn is_use(&self, text: &str, start: usize) -> bool {
        let before = text[..start].chars().next_back();
        let after = text[start + self.name.len()..].chars().next();
        !(self.php_function && before == Some('$'))
            && ![before, after]
                .into_iter()
                .flatten()
                .any(|character| self.group.is_name_character(character))
    }
}
