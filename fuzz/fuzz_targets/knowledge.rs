//! Project knowledge extraction stays bounded for arbitrary source bytes.
#![no_main]
#![forbid(unsafe_code)]

use libfuzzer_sys::fuzz_target;
use rhumbly_adapters::knowledge::{KnowledgeKind, KnowledgeLimits, extract};

fuzz_target!(|data: &[u8]| {
    let Some((&selector, source)) = data.split_first() else {
        return;
    };
    let paths = [
        "doc.md",
        "api.json",
        "api.yaml",
        "service.toml",
        "api.graphql",
        "api.proto",
        "migration.sql",
    ];
    let path = paths[usize::from(selector) % paths.len()];
    let limits = KnowledgeLimits {
        max_items: 16,
        max_citations: 4,
        ..KnowledgeLimits::default()
    };
    let result = extract(path, source, &limits);
    assert!(result.items.len() <= limits.max_items);
    assert!(
        result
            .items
            .iter()
            .filter(|item| item.kind == KnowledgeKind::Citation)
            .count()
            <= limits.max_citations
    );
    for item in result.items {
        assert!(item.byte_range.start() <= item.byte_range.end());
        assert!(item.byte_range.end() <= source.len() as u64);
    }
});
