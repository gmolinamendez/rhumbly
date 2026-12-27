//! AST queries compile safely and only emit valid UTF-8 ranges.
#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use rhumbly_adapters::AstQuery;
use rhumbly_core::Language;
use std::time::Duration;

fuzz_target!(|data: &[u8]| {
    let Some((&selector, data)) = data.split_first() else {
        return;
    };
    let language = Language::ALL[usize::from(selector) % Language::ALL.len()];
    let mut halves = data.splitn(2, |&byte| byte == 0);
    let pattern = halves.next().unwrap_or_default();
    let source = halves.next().unwrap_or(b"fn test() {}");
    let (Ok(pattern), Ok(source)) = (std::str::from_utf8(pattern), std::str::from_utf8(source))
    else {
        return;
    };
    if let Ok(query) = AstQuery::compile(language, pattern) {
        let _ = query.captures(source, Duration::from_millis(50), |range| {
            assert!(source.get(range).is_some());
            true
        });
    }
});
