#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_index::{ExtractLimits, IndexLimits, index, index_with_limits};
use rhumbly_workspace::WalkLimits;
use std::{fs, time::Duration};
use tempfile::tempdir;

#[test]
fn reindex_counts_new_content_once_and_cached_paths_separately() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    for name in ["source.rs", "copy.rs"] {
        fs::write(root.join(name), "fn source() {}").expect("write Rust source");
    }
    let first = index(root, &WalkLimits::default())
        .expect("index definitions")
        .extraction;
    assert_eq!(
        (first.extracted, first.extraction_cached, first.new_symbols),
        (1, 0, 1)
    );

    let second = index(root, &WalkLimits::default())
        .expect("reindex definitions")
        .extraction;
    assert_eq!(
        (
            second.extracted,
            second.extraction_cached,
            second.new_symbols
        ),
        (0, 2, 0)
    );
}

#[test]
fn source_over_the_extraction_input_limit_is_hashed_without_caching() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::write(root.join("source.rs"), "fn source() {}").expect("write Rust source");
    let limits = IndexLimits {
        extraction: ExtractLimits {
            max_input_bytes: 13,
            ..ExtractLimits::default()
        },
        ..IndexLimits::default()
    };

    let report = index_with_limits(root, &limits).expect("publish skipped extraction");
    assert_eq!(report.files_indexed, 1);
    assert_eq!(report.oversized, 0);
    assert_eq!(report.extraction.extraction_skipped_large, 1);
    assert_eq!(report.extraction.new_symbols, 0);
    let retried = index(root, &WalkLimits::default())
        .expect("extract with the default input bound")
        .extraction;
    assert_eq!((retried.extraction_cached, retried.new_symbols), (0, 1));
}

#[test]
fn expired_run_deadline_reports_skipped_paths_without_caching_them() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    for name in ["first.rs", "second.rs"] {
        fs::write(root.join(name), "fn source() {}").expect("write Rust source");
    }
    let limits = IndexLimits {
        extraction_deadline: Duration::ZERO,
        ..IndexLimits::default()
    };
    let expired = index_with_limits(root, &limits)
        .expect("publish after deadline")
        .extraction;
    assert_eq!(expired.extraction_skipped, 2);
    assert_eq!(expired.extraction_timeout, 0);

    let retried = index(root, &WalkLimits::default())
        .expect("retry skipped source")
        .extraction;
    assert_eq!((retried.extraction_cached, retried.new_symbols), (0, 1));
}

#[test]
fn timeout_is_retried_on_the_next_index() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::write(root.join("source.rs"), "fn source() {}").expect("write Rust source");
    let limits = IndexLimits {
        extraction: ExtractLimits {
            timeout: Duration::ZERO,
            ..ExtractLimits::default()
        },
        ..IndexLimits::default()
    };
    for _ in 0..2 {
        let timed = index_with_limits(root, &limits)
            .expect("publish despite timeout")
            .extraction;
        assert_eq!(
            (
                timed.extraction_timeout,
                timed.extraction_cached,
                timed.new_symbols
            ),
            (1, 0, 0)
        );
    }

    let retried = index(root, &WalkLimits::default())
        .expect("retry after timeout")
        .extraction;
    assert_eq!(
        (
            retried.extraction_timeout,
            retried.extraction_cached,
            retried.new_symbols
        ),
        (0, 0, 1)
    );
}
