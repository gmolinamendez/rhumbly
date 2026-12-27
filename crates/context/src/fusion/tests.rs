#![allow(clippy::expect_used)]

use super::*;
use crate::{Channel, Evidence, UnitKind, View, views::Shape};
use rhumbly_core::{ByteRange, Certainty, ContentHash, RelativePath};

fn evidence(channel: Channel, term: &str, rank: usize) -> Evidence {
    Evidence {
        channel,
        term: Some(term.to_owned()),
        via: None,
        certainty: Certainty::Explicit,
        resolution: None,
        rank,
        generic: false,
        identity: false,
        exact_name: false,
        weight: 1.0,
    }
}

fn unit(path: &str, start: u64, end: u64, evidence: Vec<Evidence>) -> Unit {
    let range = ByteRange::new(start, end).expect("range");
    Unit {
        path: RelativePath::new(path).expect("path"),
        hash: ContentHash::new([0; 32]),
        shape: Shape {
            range,
            emit: range,
            view: View::Full,
            kind: UnitKind::Definition,
            symbol: None,
        },
        extractor: "test".to_owned(),
        evidence,
    }
}

#[test]
fn score_sums_reciprocal_ranks_over_lists() {
    let both = unit(
        "a.rs",
        0,
        10,
        vec![
            evidence(Channel::Symbol, "x", 1),
            evidence(Channel::Lexical, "x", 2),
        ],
    );
    let expected: f64 = (1.0 / 61.0 + 1.0 / 62.0) * 1e6;
    assert_eq!(score(&both, false), expected.round() / 1e6);
}

#[test]
fn identity_boost_outranks_any_unboosted_unit() {
    let mut boosted = unit("b.rs", 0, 10, vec![evidence(Channel::Symbol, "A.b", 20)]);
    boosted.evidence[0].identity = true;
    let strong = unit(
        "a.rs",
        0,
        10,
        (1..=5)
            .map(|rank| evidence(Channel::Lexical, "t", rank))
            .collect(),
    );
    let ranked = rank(vec![strong, boosted], "");
    assert_eq!(ranked[0].unit.path.as_str(), "b.rs");
}

#[test]
fn list_weights_scale_each_contribution_and_test_files_are_penalized() {
    let mut weak = unit("src/a.rs", 0, 10, vec![evidence(Channel::Symbol, "new", 1)]);
    let full = score(&weak, false);
    weak.evidence[0].weight = 0.5;
    assert_eq!(score(&weak, false), (full * 0.5 * 1e6).round() / 1e6);

    let test = unit("tests/a.rs", 0, 10, vec![evidence(Channel::Symbol, "x", 1)]);
    let source = unit("src/a.rs", 0, 10, vec![evidence(Channel::Symbol, "x", 1)]);
    assert!(score(&test, false) < score(&source, false));
    assert_eq!(score(&test, true), score(&source, true));
}

#[test]
fn test_paths_match_whole_segments_and_name_words_not_substrings() {
    for path in [
        "tests/a.rs",
        "src/test/a.rs",
        "src/FooTest.cs",
        "src/FooTests.php",
        "lib/foo_test.rs",
        "lib/test_foo.py",
        "web/app.test.ts",
        "crates/store/src/tests.rs",
    ] {
        assert!(is_test_path(path), "{path}");
    }
    for path in [
        "src/latest.rs",
        "src/attestation.rs",
        "src/contest/a.rs",
        "src/protest.cs",
    ] {
        assert!(!is_test_path(path), "{path}");
    }
    assert!(task_mentions_test("add a Test for it") && task_mentions_test("tests, please"));
    assert!(!task_mentions_test("the latest contest"));
}

#[test]
fn a_demoted_relationship_list_ranks_below_a_term_backed_caller() {
    let mut generic_callee = evidence(Channel::Callees, "", 1);
    generic_callee.term = None;
    generic_callee.via = Some("Store.publish".to_owned());
    generic_callee.weight = 0.25;
    let mut lexical = evidence(Channel::Lexical, "extraction", 10);
    lexical.weight = 0.5;
    let weak = unit("src/walk.rs", 0, 10, vec![generic_callee, lexical]);
    let backed = unit(
        "src/caller.rs",
        0,
        10,
        vec![
            evidence(Channel::Callers, "x", 2),
            evidence(Channel::Lexical, "publish", 10),
        ],
    );
    let ranked = rank(vec![weak, backed], "");
    assert_eq!(ranked[0].unit.path.as_str(), "src/caller.rs");
}

#[test]
fn identity_boost_survives_a_large_fused_sum_and_exact_names_get_a_small_boost() {
    let many: Vec<Evidence> = (0..400)
        .map(|index| evidence(Channel::Lexical, &format!("t{index}"), 1))
        .collect();
    let crowd = unit("a.rs", 0, 10, many);
    let mut named = unit("b.rs", 0, 10, vec![evidence(Channel::Symbol, "A.b", 50)]);
    named.evidence[0].identity = true;
    assert!(score(&crowd, false) < 1.0);
    assert!(score(&named, false) > score(&crowd, false));

    let mut exact = unit("c.rs", 0, 10, vec![evidence(Channel::Symbol, "go", 1)]);
    let plain = score(&exact, false);
    exact.evidence[0].exact_name = true;
    assert_eq!(
        score(&exact, false),
        ((plain + EXACT_NAME_BOOST) * 1e6).round() / 1e6
    );
}

#[test]
fn a_file_unit_never_absorbs_a_symbol_definition() {
    let file = {
        let mut file = unit(
            "a.cs",
            0,
            500,
            vec![evidence(Channel::Path, "Repository.cs", 1)],
        );
        file.shape.kind = UnitKind::File;
        file
    };
    let mut definition = unit("a.cs", 100, 200, vec![evidence(Channel::Symbol, "A.b", 1)]);
    definition.shape.symbol = Some(crate::ItemSymbol {
        kind: rhumbly_core::SymbolKind::Method,
        qualified_name: "A.b".to_owned(),
    });
    let ranked = rank(vec![file, definition], "");
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].unit.shape.kind, UnitKind::Definition);
    assert_eq!(ranked[0].unit.evidence.len(), 2);
}

#[test]
fn partially_overlapping_windows_merge_into_a_bounded_union() {
    let window = |start, end, term: &str| {
        let mut window = unit(
            "a.rs",
            start,
            end,
            vec![evidence(Channel::Lexical, term, 10)],
        );
        window.shape.kind = UnitKind::Window;
        window.shape.view = View::Window;
        window
    };
    let merged = rank(vec![window(0, 300, "a"), window(200, 500, "b")], "");
    assert_eq!(merged.len(), 1);
    assert_eq!(
        (
            merged[0].unit.shape.emit.start(),
            merged[0].unit.shape.emit.end()
        ),
        (0, 500)
    );
    assert_eq!(merged[0].unit.evidence.len(), 2);

    let far = rank(vec![window(0, 1_500, "a"), window(1_000, 2_600, "b")], "");
    assert_eq!(far.len(), 1);
    assert!(far[0].unit.shape.emit.len() <= 2_000);
}

#[test]
fn ranking_is_deterministic_and_ties_break_on_path_then_start() {
    let make = || {
        vec![
            unit("b.rs", 0, 10, vec![evidence(Channel::Symbol, "x", 1)]),
            unit("a.rs", 20, 30, vec![evidence(Channel::Symbol, "y", 1)]),
            unit("a.rs", 0, 10, vec![evidence(Channel::Symbol, "z", 1)]),
        ]
    };
    let order = |units: Vec<Unit>| -> Vec<(String, u64)> {
        rank(units, "")
            .iter()
            .map(|s| (s.unit.path.to_string(), s.unit.shape.emit.start()))
            .collect()
    };
    let first = order(make());
    assert_eq!(
        first,
        [("a.rs".into(), 0), ("a.rs".into(), 20), ("b.rs".into(), 0)]
    );
    let mut reversed = make();
    reversed.reverse();
    assert_eq!(order(reversed), first);
}

#[test]
fn nested_and_overlapping_units_never_share_bytes() {
    let outer = unit("a.rs", 0, 100, vec![evidence(Channel::Symbol, "outer", 1)]);
    let inner = unit("a.rs", 10, 20, vec![evidence(Channel::Lexical, "inner", 3)]);
    let partial = unit("a.rs", 90, 150, vec![evidence(Channel::Lexical, "tail", 9)]);
    let apart = unit("a.rs", 200, 210, vec![evidence(Channel::Lexical, "far", 1)]);
    let ranked = rank(vec![inner, apart, partial, outer], "");

    let mut spans: Vec<(u64, u64)> = ranked
        .iter()
        .map(|s| (s.unit.shape.emit.start(), s.unit.shape.emit.end()))
        .collect();
    spans.sort_unstable();
    assert!(
        spans.windows(2).all(|pair| pair[0].1 <= pair[1].0),
        "{spans:?}"
    );
    assert_eq!(spans, [(0, 100), (200, 210)]);
    let merged = ranked
        .iter()
        .find(|s| s.unit.shape.emit.start() == 0)
        .expect("outer unit");
    assert_eq!(merged.unit.evidence.len(), 3);
}

#[test]
fn folding_keeps_the_best_rank_of_a_shared_list() {
    let mut first = unit("a.rs", 0, 100, vec![evidence(Channel::Lexical, "t", 7)]);
    first.absorb(&[evidence(Channel::Lexical, "t", 2)]);
    assert_eq!(first.evidence.len(), 1);
    assert_eq!(first.evidence[0].rank, 2);
}
