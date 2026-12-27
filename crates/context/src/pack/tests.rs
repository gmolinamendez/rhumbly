#![allow(clippy::expect_used)]

use super::*;
use crate::{ContextRequest, UnitKind, fusion::Scored, units::Unit, views::Shape};
use rhumbly_core::{ByteRange, ContentHash};
use rhumbly_index::{PublishedState, WalkLimits, index, read_published};
use std::time::Duration;

fn request() -> ContextRequest {
    ContextRequest {
        task: "alpha".to_owned(),
        budget_bytes: 10_000,
        limit: 10,
        language: None,
        strict: false,
        timeout: Duration::from_secs(30),
    }
}

fn scored(path: &str, hash: ContentHash, start: u64, end: u64) -> Scored {
    let range = ByteRange::new(start, end).expect("range");
    Scored {
        unit: Unit {
            path: rhumbly_core::RelativePath::new(path).expect("path"),
            hash,
            shape: Shape {
                range,
                emit: range,
                view: View::Window,
                kind: UnitKind::Window,
                symbol: None,
            },
            extractor: "test".to_owned(),
            evidence: Vec::new(),
        },
        score: 0.5,
    }
}

/// A unit whose range no longer fits the verified bytes is a skipped index entry, not a unit
/// that merely failed to fit the budget.
#[test]
fn an_unsliceable_unit_is_dropped_and_counted_not_reported_as_a_budget_omission() {
    let repo = tempfile::tempdir().expect("workspace");
    std::fs::write(repo.path().join("a.rs"), "fn alpha() {}\n").expect("write");
    index(repo.path(), &WalkLimits::default()).expect("index");
    let PublishedState::Available { snapshot, .. } = read_published(repo.path()).expect("read")
    else {
        unreachable!("index is published");
    };
    let hash = snapshot.1[0].content_hash.expect("hash");

    let request = request();
    let mut run = Run::open(repo.path(), &request).expect("run");
    let packed = pack(
        &mut run,
        vec![scored("a.rs", hash, 0, 9_999), scored("a.rs", hash, 0, 9)],
    );

    assert_eq!(packed.items.len(), 1);
    assert_eq!(packed.omitted_units, 0);
    assert!(packed.omissions.is_empty() && !packed.budget_hit);
    assert_eq!(run.skipped().invalid_index_entries, 1);
}
