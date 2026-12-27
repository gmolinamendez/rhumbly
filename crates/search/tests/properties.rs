#![allow(clippy::expect_used)]

mod common;

use common::{indexed, request, run};
use proptest::prelude::*;
use rhumbly_search::SearchMode;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn every_literal_byte_range_slices_exactly_the_needle(
        haystack in "[ab\n]{0,120}",
        needle in "[ab]{1,3}",
    ) {
        let workspace = indexed(&[("h.txt", haystack.as_bytes())]);
        let mut query = request(&needle, SearchMode::Literal);
        query.budget_bytes = rhumbly_search::MAX_BUDGET_BYTES;
        let report = run(workspace.path(), &query);
        prop_assert!(report.truncation.reason.is_none());
        for hit in &report.hits {
            let range = hit.byte_range.expect("range");
            let start = usize::try_from(range.start()).expect("start");
            let end = usize::try_from(range.end()).expect("end");
            prop_assert_eq!(&haystack.as_bytes()[start..end], needle.as_bytes());
        }
        // Per-line, non-overlapping count must agree with the reported total.
        let expected: usize = haystack.lines().map(|line| line.matches(needle.as_str()).count()).sum();
        prop_assert_eq!(report.hits.len(), expected);
    }
}
