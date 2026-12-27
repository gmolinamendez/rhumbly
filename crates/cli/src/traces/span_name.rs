//! Decides whether a span name is safe to persist as evidence.

pub(super) const REDACTED: &str = "[redacted]";

const MAX_NAME_BYTES: usize = 128;
const MAX_SEGMENT_BYTES: usize = 64;
/// Segments shorter than this are too short to judge by their character mix.
const MIN_RANDOM_BYTES: usize = 16;
const MAX_DIGITS_IN_LONG_SEGMENT: usize = 2;
/// Longest run of letters of one case that still reads as a word.
const MAX_WORD_BYTES: usize = 20;
/// Longest run of consonants, across word boundaries, accepted in a name.
const MAX_CONSONANTS: usize = 7;
const TOKEN_PREFIXES: &[&str] = &[
    "AKIA",
    "ASIA",
    "AIza",
    "eyJ",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "hf_",
    "npm_",
    "pypi_",
    "rk_live_",
    "rk_test_",
    "sk_live_",
    "sk_test_",
    "whsec_",
    "xoxb",
    "xoxp",
];

/// Accepts dotted or `::`-separated identifiers that do not resemble credentials.
/// Paths, URLs, separators and free text never qualify.
pub(super) fn is_safe_identifier(name: &str) -> bool {
    name.len() <= MAX_NAME_BYTES
        && name
            .split("::")
            .flat_map(|part| part.split('.'))
            .all(|segment| {
                is_identifier(segment) && !has_token_prefix(segment) && !looks_random(segment)
            })
}

fn is_identifier(segment: &str) -> bool {
    let mut bytes = segment.bytes();
    segment.len() <= MAX_SEGMENT_BYTES
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn has_token_prefix(segment: &str) -> bool {
    TOKEN_PREFIXES
        .iter()
        .any(|prefix| segment.starts_with(prefix))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CharacterClass {
    Lower,
    Upper,
    Digit,
}

/// Flags long segments whose digits, word starts, capitals or unbroken letter
/// runs do not fit an identifier made of words.
fn looks_random(segment: &str) -> bool {
    if segment.len() < MIN_RANDOM_BYTES {
        return false;
    }
    if has_long_consonant_run(segment) {
        return true;
    }
    let (mut lowers, mut uppers, mut digits) = (0_usize, 0_usize, 0_usize);
    let (mut word_starts, mut run) = (0_usize, 0_usize);
    let mut previous = None;
    for byte in segment.bytes() {
        let class = match byte {
            b'_' => {
                run = 0;
                continue;
            }
            b'0'..=b'9' => CharacterClass::Digit,
            b'A'..=b'Z' => CharacterClass::Upper,
            _ => CharacterClass::Lower,
        };
        if previous == Some(class) {
            run += 1;
        } else {
            // Upper to lower continues a capitalized word instead of starting one.
            let continues_word =
                previous == Some(CharacterClass::Upper) && class == CharacterClass::Lower;
            word_starts += usize::from(previous.is_some() && !continues_word);
            run = 1;
        }
        if run > MAX_WORD_BYTES {
            return true;
        }
        match class {
            CharacterClass::Lower => lowers += 1,
            CharacterClass::Upper => uppers += 1,
            CharacterClass::Digit => digits += 1,
        }
        previous = Some(class);
    }
    let characters = lowers + uppers + digits;
    let mostly_capitals = lowers > 0 && uppers * 5 > characters * 2;
    digits > MAX_DIGITS_IN_LONG_SEGMENT || word_starts * 3 > characters || mostly_capitals
}

fn has_long_consonant_run(segment: &str) -> bool {
    segment
        .split(|character: char| {
            !character.is_ascii_alphabetic() || "aeiouyAEIOUY".contains(character)
        })
        .any(|run| run.len() > MAX_CONSONANTS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_ordinary_qualified_identifiers() {
        for name in [
            "run",
            "worker.run",
            "rhumbly_index::reconcile::reconcile_once",
            "OrderService.HandleCustomerSubscriptionUpdatedAsync",
            "get_user_by_id_or_name",
            "UserService.GetUserByIdAsync",
            "getUserByIdAsync",
            "PaymentService.GetAllByUserIdAsync",
            "FindOneByIdAndUpdate",
            "IsUserInRoleAsync",
            "Base64UrlEncodeAsync",
            "SaveAsPdfToS3Async",
            "ApiV1UsersIdOrdersController",
            "MAX_CONCURRENT_REQUESTS",
            "SocketsHttpHandler",
            "sha256",
        ] {
            assert!(is_safe_identifier(name), "{name}");
        }
    }

    #[test]
    fn rejects_credentials_paths_and_free_text() {
        for name in [
            "",
            "token=private",
            "call private",
            "worker..run",
            "a:b",
            "/users/alice/reset",
            "https://example.invalid/reset",
            "ghp_short",
            "client.sk_live_abc",
            "AKIAIOSFODNNEXAMPLE",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhIn0.c2ln",
            "session.d41d8cd98f00b204e9800998ecf8427e",
            "aQxWzRtYpLkJhGfDsVbN",
            "kRtbQzmWpvXhcnJdyLgf",
            "QWXKaJZRTYPLmNBVC",
            "qwhzkdjfnvbsmtrplxcgw",
        ] {
            assert!(!is_safe_identifier(name), "{name}");
        }
        assert!(!is_safe_identifier(&"run.".repeat(40)));
        assert!(!is_safe_identifier(&["word"; 33].join(".")));
    }
}
