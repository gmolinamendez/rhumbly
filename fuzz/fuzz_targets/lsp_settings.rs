//! Exercise validation and JSON conversion of untrusted workspace LSP settings.
#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use rhumbly_workspace::parse_lsp_settings;

fuzz_target!(|bytes: &[u8]| {
    if let Ok(Some(settings)) = parse_lsp_settings(bytes, "rust") {
        assert!(settings.is_object());
    }
});
