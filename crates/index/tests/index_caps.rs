#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_core::Freshness;
use rhumbly_index::{IndexError, WalkLimits, index, status};
use std::fs;
use tempfile::tempdir;

#[test]
fn exceeding_the_total_byte_limit_fails_before_publishing() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::write(root.join("a.txt"), "12345").expect("write file");
    fs::write(root.join("b.txt"), "67890").expect("write file");
    let limits = WalkLimits {
        max_total_bytes: 9,
        ..WalkLimits::default()
    };

    let error = index(root, &limits).expect_err("limit exceeded");

    assert!(matches!(error, IndexError::TotalBytesExceeded(9)));
    assert_eq!(
        status(root).expect("status").freshness,
        Freshness::Unavailable
    );
    let within = WalkLimits {
        max_total_bytes: 10,
        ..WalkLimits::default()
    };
    index(root, &within).expect("exactly at the limit is allowed");
}
