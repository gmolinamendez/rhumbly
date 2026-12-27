//! RelativePath validation never panics and never accepts traversal or absolute paths.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rhumbly_core::RelativePath;

fuzz_target!(|input: &str| {
    if let Ok(path) = RelativePath::new(input) {
        let text = path.as_str();
        assert!(!text.is_empty());
        assert!(!text.starts_with('/'));
        assert!(!text.contains('\0'));
        assert!(
            text.split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
        );
    }
});
