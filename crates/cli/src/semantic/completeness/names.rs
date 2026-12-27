//! Whole-identifier matching for the languages that one server renames together.

use rhumbly_core::{Language, RelativePath};
use std::path::Path;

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

/// The identifier that contains `offset` or ends there.
pub(super) fn identifier_at(source: &str, offset: usize, group: LanguageGroup) -> Option<&str> {
    let (before, after) = source.split_at_checked(offset)?;
    let outside = |character| !group.is_name_character(character);
    let start = before
        .char_indices()
        .rev()
        .find(|(_, character)| outside(*character))
        .map_or(0, |(index, character)| index + character.len_utf8());
    let end = offset + after.find(outside).unwrap_or(after.len());
    source.get(start..end).filter(|name| !name.is_empty())
}

/// Whether `text` has `name` as a whole identifier.
pub(super) fn contains_name(text: &str, name: &str, group: LanguageGroup) -> bool {
    if group == LanguageGroup::Other(Some(Language::Php)) {
        // PHP ignores the case of function, method and class names.
        return has_whole(
            &text.to_ascii_lowercase(),
            &name.to_ascii_lowercase(),
            group,
        );
    }
    has_whole(text, name, group)
}

fn has_whole(text: &str, name: &str, group: LanguageGroup) -> bool {
    text.match_indices(name).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + name.len()..].chars().next();
        ![before, after]
            .into_iter()
            .flatten()
            .any(|character| group.is_name_character(character))
    })
}
