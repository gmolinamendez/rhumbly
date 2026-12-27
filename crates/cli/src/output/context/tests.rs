#![allow(clippy::expect_used)]

use super::{compact_item, fields::ItemFields};
use rhumbly_context::{
    Channel, ContextItem, Evidence, ItemProvenance, ItemSymbol, UnitKind, View, item_cost,
};
use rhumbly_core::{ByteRange, Certainty, ContentHash, RelativePath, Revision, SymbolKind};
use serde::Serialize;

#[derive(Serialize)]
struct Wrapper<'a> {
    items: Vec<ItemFields<'a>>,
}

fn widest_evidence() -> Evidence {
    Evidence {
        channel: Channel::Callers,
        term: Some(String::new()),
        via: Some(String::new()),
        certainty: Certainty::Candidate,
        resolution: Some("name_match"),
        rank: usize::MAX,
        generic: true,
        identity: true,
        exact_name: true,
        weight: 0.999_999,
    }
}

/// An item with empty strings and the widest fixed fields: maximum-width numbers, 64-character
/// digests and the longest labels.
fn widest_item(evidence_entries: usize) -> ContextItem {
    ContextItem {
        rank: usize::MAX,
        path: RelativePath::new("p").expect("path"),
        byte_range: ByteRange::new(u64::MAX - 1, u64::MAX).expect("range"),
        line: u64::MAX,
        view: View::FileHead,
        unit_kind: UnitKind::Definition,
        symbol: Some(ItemSymbol {
            kind: SymbolKind::TypeAlias,
            qualified_name: String::new(),
        }),
        text: String::new(),
        score: 1.999_999,
        evidence: vec![widest_evidence(); evidence_entries],
        provenance: ItemProvenance {
            revision: Some(Revision::new("f".repeat(64)).expect("revision")),
            file_hash: ContentHash::new([0xff; 32]),
            extractor: String::new(),
            certainty: Certainty::Explicit,
        },
        handle: Some(String::new()),
    }
}

/// Bytes the item adds to a pretty-printed envelope, which is the widest of the three formats.
fn pretty_bytes(item: &ContextItem) -> usize {
    let with = serde_json::to_string_pretty(&Wrapper {
        items: vec![ItemFields::from(item)],
    })
    .expect("serialize");
    let without = serde_json::to_string_pretty(&Wrapper { items: Vec::new() }).expect("serialize");
    with.len() - without.len()
}

#[test]
fn item_cost_covers_the_widest_serialized_item_in_every_format() {
    for entries in [0, 1, 3, 8] {
        let item = widest_item(entries);
        let charged = item_cost(&item);
        let jsonl = serde_json::to_string(&ItemFields::from(&item)).expect("serialize");
        let mut compact = String::new();
        compact_item(&mut compact, &item);

        assert!(
            pretty_bytes(&item) < charged,
            "{entries}: {} >= {charged}",
            pretty_bytes(&item)
        );
        assert!(jsonl.len() < charged);
        assert!(compact.len() < charged);
    }
}
