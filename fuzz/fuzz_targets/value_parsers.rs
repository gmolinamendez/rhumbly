//! ContentHash, Revision and SymbolKind parsing never panic and round-trip (hex case-insensitively) when accepted.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rhumbly_core::{ContentHash, Revision, SymbolKind};
use std::str::FromStr;

fuzz_target!(|input: &str| {
    if let Ok(hash) = ContentHash::from_str(input) {
        assert!(hash.to_string().eq_ignore_ascii_case(input));
    }
    if let Ok(revision) = Revision::from_str(input) {
        assert!(revision.as_str().eq_ignore_ascii_case(input));
    }
    if let Ok(kind) = SymbolKind::from_str(input) {
        assert_eq!(kind.as_str(), input);
    }
});
