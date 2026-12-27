//! Expansion handle decoding never panics, and every accepted handle is the canonical text.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rhumbly_context::{Handle, MAX_HANDLE_BYTES};

fuzz_target!(|input: &str| {
    if let Ok(handle) = Handle::decode(input) {
        assert!(input.len() <= MAX_HANDLE_BYTES);
        assert_eq!(handle.encode(), input);
        assert!(!handle.range.is_empty());
    }
});
