//! Stopwords and identifier sub-words.

/// Shortest identifier or sub-word kept, in bytes.
pub(super) const MIN_IDENTIFIER_BYTES: usize = 3;

/// Words that never become identifier terms, including the abbreviations `e.g`, `i.e` and `etc`. Function words and generic task verbs only;
/// quoted, qualified and path terms are never filtered.
pub(super) const STOPWORDS: &[&str] = &[
    "about",
    "add",
    "after",
    "all",
    "also",
    "and",
    "any",
    "are",
    "because",
    "been",
    "before",
    "being",
    "but",
    "can",
    "change",
    "could",
    "did",
    "does",
    "doing",
    "done",
    "e.g",
    "each",
    "else",
    "etc",
    "fix",
    "for",
    "from",
    "get",
    "had",
    "has",
    "have",
    "how",
    "i.e",
    "implement",
    "into",
    "its",
    "just",
    "make",
    "may",
    "need",
    "needs",
    "new",
    "not",
    "now",
    "off",
    "only",
    "other",
    "our",
    "out",
    "over",
    "please",
    "should",
    "some",
    "than",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "too",
    "under",
    "update",
    "use",
    "using",
    "want",
    "was",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
];

/// Whether `word` is a stopword. Only all-lowercase spellings match, so `Update` and `New`,
/// which are likelier to be identifiers, are kept.
pub(super) fn is_stopword(word: &str) -> bool {
    STOPWORDS.binary_search(&word).is_ok()
}

/// Lowercase sub-words of an identifier split at `_` and camelCase boundaries, for the
/// lexical channel. Sub-words shorter than 3 bytes, stopwords and the identifier itself
/// are dropped.
pub fn sub_words(identifier: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let characters: Vec<char> = identifier.chars().collect();
    for (index, &character) in characters.iter().enumerate() {
        let boundary = character == '_'
            || (character.is_ascii_uppercase()
                && !current.is_empty()
                && (characters[index - 1].is_ascii_lowercase()
                    || characters
                        .get(index + 1)
                        .is_some_and(char::is_ascii_lowercase)));
        if boundary && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        if character != '_' {
            current.push(character.to_ascii_lowercase());
        }
    }
    words.push(current);
    let whole = identifier.to_ascii_lowercase();
    let mut kept: Vec<String> = Vec::new();
    for word in words {
        if word.len() >= MIN_IDENTIFIER_BYTES
            && word != whole
            && !is_stopword(&word)
            && !kept.contains(&word)
        {
            kept.push(word);
        }
    }
    kept
}
