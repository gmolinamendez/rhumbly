//! Intent-term extraction from the task text.
//!
//! Terms are identifiers (3 or more characters, minus a fixed stopword list), qualified names
//! (`Store.publish_generation`, `Foo::bar`, `App\Models\User`), path-like tokens and quoted
//! literals. Extraction is deterministic: terms keep task order and duplicates are dropped.

use std::collections::BTreeSet;
use words::MIN_IDENTIFIER_BYTES;

/// Longest accepted task text in bytes.
pub const MAX_TASK_BYTES: usize = 4096;
/// Most terms kept.
pub const MAX_TERMS: usize = 32;
/// Longest quoted literal kept as one term, in bytes.
const MAX_LITERAL_BYTES: usize = 256;

/// Extensions that make a bare token path-like.
const PATH_EXTENSIONS: &[&str] = &[
    "c", "cpp", "cs", "css", "go", "h", "html", "java", "js", "json", "lock", "md", "php", "py",
    "rs", "sh", "sql", "toml", "ts", "xml", "yaml", "yml",
];

/// What a term looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermKind {
    /// A single identifier.
    Identifier,
    /// Two or more identifiers joined by `.`, `::` or `\`.
    Qualified,
    /// A token containing `/` or ending in a known source extension.
    Path,
    /// A quoted string.
    Literal,
}

impl TermKind {
    /// Returns the stable wire label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Identifier => "identifier",
            Self::Qualified => "qualified",
            Self::Path => "path",
            Self::Literal => "literal",
        }
    }
}

/// One extracted term.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    /// The term as written in the task.
    pub text: String,
    /// What it looks like.
    pub kind: TermKind,
}

impl Term {
    /// The spelling with `::` and `\` replaced by `.`, as symbol lookup expects.
    pub fn dotted(&self) -> String {
        self.text.replace("::", ".").replace('\\', ".")
    }
}

/// Extracted terms and whether the cap dropped any.
#[derive(Debug, Default)]
pub struct Terms {
    /// Terms in task order.
    pub terms: Vec<Term>,
    /// More than [`MAX_TERMS`] distinct terms were found.
    pub capped: bool,
}

/// Extracts intent terms from `task`.
pub fn extract_terms(task: &str) -> Terms {
    let mut found = Terms::default();
    let mut seen = BTreeSet::new();
    for (quoted, segment) in segments(task) {
        if quoted && segment.contains(char::is_whitespace) {
            let literal = segment.trim();
            if !literal.is_empty() && literal.len() <= MAX_LITERAL_BYTES {
                push(&mut found, &mut seen, literal, TermKind::Literal);
            }
            continue;
        }
        for chunk in segment.split_whitespace() {
            classify(chunk, &mut found, &mut seen);
        }
    }
    found
}

fn push(found: &mut Terms, seen: &mut BTreeSet<(u8, String)>, text: &str, kind: TermKind) {
    if !seen.insert((kind as u8, text.to_owned())) {
        return;
    }
    if found.terms.len() == MAX_TERMS {
        found.capped = true;
        return;
    }
    found.terms.push(Term {
        text: text.to_owned(),
        kind,
    });
}

/// Splits the task into plain and quoted segments in order. An unmatched quote is plain text.
fn segments(task: &str) -> Vec<(bool, &str)> {
    let mut parts = Vec::new();
    let mut rest = task;
    while let Some(open) = rest.find(['"', '`']) {
        let quote = &rest[open..=open];
        let after = &rest[open + 1..];
        let Some(close) = after.find(quote) else {
            break;
        };
        parts.push((false, &rest[..open]));
        if close > 0 {
            parts.push((true, &after[..close]));
        }
        rest = &after[close + 1..];
    }
    parts.push((false, rest));
    parts
}

fn classify(chunk: &str, found: &mut Terms, seen: &mut BTreeSet<(u8, String)>) {
    let trimmed = chunk
        .trim_matches(|c| "()[]{}<>,;!?'\"`*".contains(c))
        .trim_end_matches(['.', ':']);
    let token = strip_location(strip_location(trimmed));
    if token.is_empty() || is_stopword(token) {
        return;
    }
    if is_path(token) {
        push(found, seen, token, TermKind::Path);
    } else if is_qualified(token) {
        push(found, seen, token, TermKind::Qualified);
    } else {
        for word in identifier_runs(token) {
            if word.len() >= MIN_IDENTIFIER_BYTES && !is_stopword(word) {
                push(found, seen, word, TermKind::Identifier);
            }
        }
    }
}

/// Removes one trailing `:digits` position suffix, as in `src/main.rs:42:7`.
fn strip_location(token: &str) -> &str {
    match token.rsplit_once(':') {
        Some((head, tail))
            if !head.is_empty()
                && !head.ends_with(':')
                && !tail.is_empty()
                && tail.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            head
        }
        _ => token,
    }
}

/// Extensions of languages whose files conventionally start with an uppercase letter.
const CAPITALIZED_FILE_EXTENSIONS: &[&str] = &["cs", "java", "kt", "php", "swift"];

/// A token with `/` is a path. A dotted token is a path only when its extension is a known
/// source extension and its first segment looks like a file stem. An uppercase-initial first
/// segment (`Response.json`) reads as a qualified name unless the extension belongs to a
/// language whose files are capitalized (`Repository.cs`).
fn is_path(token: &str) -> bool {
    let valid = token
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/'))
        && token.chars().any(|c| c.is_ascii_alphanumeric());
    if !valid {
        return false;
    }
    if token.contains('/') {
        return true;
    }
    let Some((stem, extension)) = token.rsplit_once('.').filter(|(stem, _)| !stem.is_empty())
    else {
        return false;
    };
    let extension = extension.to_ascii_lowercase();
    let capitalized = stem.starts_with(|c: char| c.is_ascii_uppercase());
    PATH_EXTENSIONS.contains(&extension.as_str())
        && (!capitalized || CAPITALIZED_FILE_EXTENSIONS.contains(&extension.as_str()))
}

fn is_identifier(text: &str) -> bool {
    let mut characters = text.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_qualified(token: &str) -> bool {
    let dotted = token.replace("::", ".").replace('\\', ".");
    let mut segments = dotted.split('.');
    segments.clone().count() >= 2 && segments.all(is_identifier)
}

/// Maximal ASCII word runs that start with a letter or underscore.
fn identifier_runs(text: &str) -> Vec<&str> {
    let mut runs = Vec::new();
    let mut start = None;
    for (index, character) in text.char_indices().chain([(text.len(), ' ')]) {
        let word = character.is_ascii_alphanumeric() || character == '_';
        match (start, word) {
            (None, true) => start = Some(index),
            (Some(from), false) => {
                if is_identifier(&text[from..index]) {
                    runs.push(&text[from..index]);
                }
                start = None;
            }
            _ => {}
        }
    }
    runs
}

mod words;

use words::is_stopword;
pub use words::sub_words;

#[cfg(test)]
mod tests;
