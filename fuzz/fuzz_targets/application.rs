//! Application extractors preserve source bounds for arbitrary input bytes.
#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use rhumbly_adapters::application::{AppLimits, adapters};

fuzz_target!(|source: &[u8]| {
    let limits = AppLimits::default();
    for path in [
        "Program.cs",
        "routes.php",
        "Dockerfile",
        "compose.yaml",
        ".github/workflows/ci.yml",
    ] {
        for adapter in adapters() {
            let result = adapter.extract(path, source, limits);
            assert!(result.facts.len() <= limits.max_facts);
            if source.len() > limits.max_input_bytes {
                assert!(result.facts.is_empty());
            }
            for fact in result.facts {
                assert!(fact.byte_range.start() <= fact.byte_range.end());
                assert!(fact.byte_range.end() <= source.len() as u64);
            }
        }
    }
});
