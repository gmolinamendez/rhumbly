//! Offline tokenization for serialized context results.

use crate::ContextError;
use std::str::FromStr;

/// Selects the unit of a context or expansion budget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tokenizer {
    /// Legacy byte budget, with estimated token usage.
    #[default]
    Bytes,
    /// Exact lexical tokens for Rhumbly code and output.
    RhumblyCodeV1,
}

impl Tokenizer {
    /// Stable command-line and wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::RhumblyCodeV1 => "rhumbly-code-v1",
        }
    }
}

impl FromStr for Tokenizer {
    type Err = ContextError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "bytes" => Ok(Self::Bytes),
            "rhumbly-code-v1" => Ok(Self::RhumblyCodeV1),
            _ => Err(ContextError::UnknownTokenizer(name.to_owned())),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    Identifier,
    Number,
    Whitespace,
}

/// Counts `rhumbly-code-v1` tokens in linear time without allocating.
/// Letter/underscore runs, ASCII digit runs, and whitespace runs each form one token.
/// Other Unicode scalars and each invalid UTF-8 byte form individual tokens.
pub fn count_code_tokens(bytes: &[u8]) -> usize {
    let mut count = 0;
    for chunk in bytes.utf8_chunks() {
        let mut previous = None;
        for character in chunk.valid().chars() {
            let current = match character {
                '0'..='9' => Some(Run::Number),
                '_' => Some(Run::Identifier),
                character if character.is_alphabetic() => Some(Run::Identifier),
                character if character.is_whitespace() => Some(Run::Whitespace),
                _ => None,
            };
            if current.is_none() || current != previous {
                count += 1;
            }
            previous = current;
        }
        count += chunk.invalid().len();
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn counts_lexical_runs_and_invalid_bytes() {
        assert_eq!(count_code_tokens("λ_var42 \t+=\n🚀".as_bytes()), 7);
        assert_eq!(count_code_tokens(b"\xffa\xf0\x80b"), 5);
    }

    proptest! {
        #[test]
        fn utf8_counts_are_deterministic_and_additive_with_a_boundary(left: String, right: String) {
            let left_count = count_code_tokens(left.as_bytes());
            let right_count = count_code_tokens(right.as_bytes());
            let joined = format!("{left}{right}");
            let count = count_code_tokens(joined.as_bytes());
            prop_assert_eq!(count, count_code_tokens(joined.as_bytes()));
            prop_assert!(count <= joined.chars().count());
            prop_assert!(count <= left_count + right_count);
            prop_assert!(count >= (left_count + right_count).saturating_sub(1));
            let separated = format!("{left}.{right}");
            prop_assert_eq!(count_code_tokens(separated.as_bytes()), left_count + right_count + 1);
        }

        #[test]
        fn arbitrary_bytes_are_bounded(bytes: Vec<u8>) {
            prop_assert!(count_code_tokens(&bytes) <= bytes.len());
        }
    }
}
