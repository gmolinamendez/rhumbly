#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use rhumbly_search::query::Pattern;

fuzz_target!(|input: &str| {
    let _ = Pattern::parse(input);
});
