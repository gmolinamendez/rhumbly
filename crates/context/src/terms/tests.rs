#![allow(clippy::expect_used)]

use super::words::STOPWORDS;
use super::*;

fn texts(terms: &Terms) -> Vec<(&str, TermKind)> {
    terms
        .terms
        .iter()
        .map(|term| (term.text.as_str(), term.kind))
        .collect()
}

#[test]
fn stopwords_stay_sorted_for_binary_search() {
    assert!(STOPWORDS.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn extracts_identifiers_without_stopwords_or_short_words() {
    let terms = extract_terms("fix publish_generation when extraction times out");
    assert_eq!(
        texts(&terms),
        [
            ("publish_generation", TermKind::Identifier),
            ("extraction", TermKind::Identifier),
            ("times", TermKind::Identifier),
        ]
    );
}

#[test]
fn extracts_qualified_paths_and_literals_in_task_order() {
    let terms = extract_terms(
        "fix Repository.Refresh in `src/repo.rs` when \"connection refused\" or Foo::bar and App\\Models\\User",
    );
    assert_eq!(
        texts(&terms),
        [
            ("Repository.Refresh", TermKind::Qualified),
            ("src/repo.rs", TermKind::Path),
            ("connection refused", TermKind::Literal),
            ("Foo::bar", TermKind::Qualified),
            ("App\\Models\\User", TermKind::Qualified),
        ]
    );
    assert_eq!(terms.terms[3].dotted(), "Foo.bar");
}

#[test]
fn quoted_single_tokens_are_classified_not_kept_as_literals() {
    let terms = extract_terms("see `Store.publish_generation` and \"retry_count\"");
    assert_eq!(
        texts(&terms),
        [
            ("see", TermKind::Identifier),
            ("Store.publish_generation", TermKind::Qualified),
            ("retry_count", TermKind::Identifier),
        ]
    );
}

#[test]
fn drops_duplicates_and_trailing_punctuation() {
    let terms = extract_terms("Widget, Widget. widget? (Widget)");
    assert_eq!(
        texts(&terms),
        [
            ("Widget", TermKind::Identifier),
            ("widget", TermKind::Identifier)
        ]
    );
}

#[test]
fn unmatched_quote_is_plain_text() {
    let terms = extract_terms("handle the \"unfinished quote here");
    assert_eq!(terms.terms.first().map(|t| t.text.as_str()), Some("handle"));
    assert!(terms.terms.iter().all(|t| t.kind == TermKind::Identifier));
}

#[test]
fn caps_terms_and_reports_it() {
    let task = (0..40)
        .map(|index| format!("name{index}"))
        .collect::<Vec<_>>()
        .join(" ");
    let terms = extract_terms(&task);
    assert_eq!(terms.terms.len(), MAX_TERMS);
    assert!(terms.capped);
}

#[test]
fn splits_identifiers_into_sub_words() {
    assert_eq!(sub_words("publish_generation"), ["publish", "generation"]);
    assert_eq!(
        sub_words("parseHTTPResponse"),
        ["parse", "http", "response"]
    );
    assert!(sub_words("store").is_empty());
}

#[test]
fn arbitrary_text_never_panics_and_respects_every_bound() {
    let alphabet: Vec<char> = "ab_.:\\/\"` \n\té0-9XY".chars().collect();
    let mut state = 12_345_u64;
    for round in 0..2_000_usize {
        let text: String = (0..round % 200)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                alphabet[usize::try_from(state >> 33).unwrap_or(0) % alphabet.len()]
            })
            .collect();
        let terms = extract_terms(&text);
        assert!(terms.terms.len() <= MAX_TERMS);
        assert!(terms.terms.iter().all(|term| !term.text.is_empty()));
    }
}

#[test]
fn strips_position_suffixes_and_abbreviations() {
    let terms = extract_terms("see src/main.rs:42:7 and store.rs:9, e.g. Update or New, etc.");
    assert_eq!(
        texts(&terms),
        [
            ("see", TermKind::Identifier),
            ("src/main.rs", TermKind::Path),
            ("store.rs", TermKind::Path),
            ("Update", TermKind::Identifier),
            ("New", TermKind::Identifier),
        ]
    );
}

#[test]
fn capitalized_dotted_tokens_are_paths_only_for_capitalized_languages() {
    let terms = extract_terms("Response.json Repository.cs Report.php config.toml");
    assert_eq!(
        texts(&terms),
        [
            ("Response.json", TermKind::Qualified),
            ("Repository.cs", TermKind::Path),
            ("Report.php", TermKind::Path),
            ("config.toml", TermKind::Path),
        ]
    );
}
