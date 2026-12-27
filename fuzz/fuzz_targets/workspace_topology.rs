//! Exercise untrusted workspace manifests through actual discovery.
#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use rhumbly_workspace::discover_topology;
use std::fs;

fuzz_target!(|bytes: &[u8]| {
    let Some((&selector, input)) = bytes.split_first() else {
        return;
    };
    let workspace = tempfile::tempdir().expect("create fuzz workspace");
    let root = workspace.path();
    let names = [
        ".gitmodules",
        "Cargo.toml",
        "package.json",
        "pnpm-workspace.yaml",
        ".gitignore",
        ".rhumblyignore",
    ];
    for (index, name) in names.iter().enumerate() {
        let contents = if index == usize::from(selector) % names.len() {
            input
        } else {
            &[]
        };
        fs::write(root.join(name), contents).expect("write fuzz workspace");
    }
    let report = discover_topology(root).expect("inspect fuzz workspace");
    assert!(report.submodules.iter().all(|module| !module.present));
});
