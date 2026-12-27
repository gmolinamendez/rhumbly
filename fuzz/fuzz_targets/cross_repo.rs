#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use rhumbly_adapters::cross_repo::{CrossRepoLimits, extract};

fuzz_target!(|data: &[u8]| {
    let Some((&selector, bytes)) = data.split_first() else {
        return;
    };
    let formats = [
        "Cargo.toml",
        "Cargo.lock",
        "composer.json",
        "composer.lock",
        "app.csproj",
        "packages.lock.json",
        "package.json",
        "package-lock.json",
        "rhumbly-services.json",
        "go.mod",
    ];
    let limits = CrossRepoLimits {
        max_packages: 32,
        max_dependencies: 64,
        ..CrossRepoLimits::default()
    };
    if let Ok(result) = extract(
        formats[usize::from(selector) % formats.len()],
        bytes,
        &limits,
    ) {
        assert!(result.facts.len() <= limits.max_packages + limits.max_dependencies);
        for fact in result.facts {
            assert!(!fact.byte_range.is_empty());
            assert!(fact.byte_range.end() <= bytes.len() as u64);
        }
    }
});
