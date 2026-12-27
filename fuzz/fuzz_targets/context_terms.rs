//! Task term extraction never panics and respects its count and shape bounds.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rhumbly_context::{MAX_TERMS, TermKind, extract_terms, sub_words};

fuzz_target!(|input: &str| {
    let terms = extract_terms(input);
    assert!(terms.terms.len() <= MAX_TERMS);
    for term in &terms.terms {
        assert!(!term.text.is_empty());
        if term.kind == TermKind::Identifier {
            assert!(sub_words(&term.text).iter().all(|word| word.len() >= 3));
        }
    }
});
