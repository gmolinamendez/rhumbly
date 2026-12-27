use super::*;
use crate::{Budget, pack};
use std::time::Duration;

fn span(start: usize, end: usize, symbol: Option<&str>) -> Span {
    Span {
        path: "fixture.rs".into(),
        start_byte: start,
        end_byte: end,
        enclosing_symbol: symbol.map(str::to_owned),
    }
}

fn output(spans: impl IntoIterator<Item = Span>) -> Output {
    pack(
        spans,
        Budget {
            bytes: 100,
            timeout: Duration::from_secs(1),
        },
    )
}

#[test]
fn context_unions_overlap_before_testing_half_coverage() {
    let truth = [span(10, 20, None)];
    let duplicate = output([span(8, 14, None), span(9, 14, None)]);
    let complementary = output([span(8, 13, None), span(13, 15, None)]);
    let duplicate_scores = score(Kind::Context, &truth, Some(&duplicate));
    let complement_scores = score(Kind::Context, &truth, Some(&complementary));
    for name in ["context_span_recall", "context_byte_precision"] {
        assert!(complement_scores[name].value() > duplicate_scores[name].value());
    }
    assert!(
        score(Kind::Context, &truth, None)["context_file_recall"].value()
            < complement_scores["context_file_recall"].value()
    );
}

#[test]
fn definition_uses_rank_and_annotated_range() {
    let truth = [span(15, 25, None)];
    let output = output([span(1, 10, None), span(17, 25, None)]);
    let scores = score(Kind::Definition, &truth, Some(&output));
    assert!(scores["definition_hit_at_5"].value() > scores["definition_hit_at_1"].value());
}

#[test]
fn callers_deduplicate_sites_and_distinguish_enclosing_symbols() {
    let truth = [
        span(8, 11, Some("First.Run")),
        span(21, 24, Some("Second.Run")),
    ];
    let repeated = output([
        span(8, 11, Some("First.Run")),
        span(14, 17, Some("First.Run")),
    ]);
    let distinct = output([
        span(8, 11, Some("First.Run")),
        span(21, 24, Some("Second.Run")),
    ]);
    let repeated = score(Kind::Callers, &truth, Some(&repeated));
    let distinct = score(Kind::Callers, &truth, Some(&distinct));
    assert!(distinct["callers_recall"].value() > repeated["callers_recall"].value());
    assert!(distinct["callers_f1"].value() > repeated["callers_f1"].value());
    assert_eq!(
        distinct["callers_precision"].value(),
        repeated["callers_precision"].value()
    );
}

#[test]
fn unnamed_caller_spans_reduce_precision_without_changing_recall() {
    let caller = span(8, 11, Some("First.Run"));
    let truth = [caller.clone()];
    let named = output([caller.clone()]);
    let unnamed = output([caller, span(12, 16, None), span(16, 21, None)]);
    let named = score(Kind::Callers, &truth, Some(&named));
    let unnamed = score(Kind::Callers, &truth, Some(&unnamed));
    assert!(unnamed["callers_precision"].value() < named["callers_precision"].value());
    assert_eq!(
        unnamed["callers_recall"].value(),
        named["callers_recall"].value()
    );
}

#[test]
fn failed_attempt_precision_uses_the_expected_quantity() {
    let truth = [span(8, 11, Some("First.Run"))];
    let matching = output(truth.clone());
    let hit = score(Kind::Callers, &truth, Some(&matching));
    let failed = score(Kind::Callers, &truth, None);
    assert_eq!(
        failed["callers_precision"].denominator,
        hit["callers_precision"].denominator
    );
    assert!(failed["callers_precision"].value() < hit["callers_precision"].value());
    let hit = score(Kind::Context, &truth, Some(&matching));
    let failed = score(Kind::Context, &truth, None);
    assert_eq!(
        failed["context_byte_precision"].denominator,
        hit["context_byte_precision"].denominator
    );
    assert!(failed["context_byte_precision"].value() < hit["context_byte_precision"].value());
}

#[test]
fn successful_empty_truth_and_output_score_like_a_perfect_match() {
    let truth = [span(8, 11, Some("First.Run"))];
    let matching = output(truth.clone());
    let perfect = score(Kind::Callers, &truth, Some(&matching));
    let empty = score(Kind::Callers, &[], Some(&output([])));
    let failed = score(Kind::Callers, &[], None);
    for metric in ["callers_precision", "callers_recall", "callers_f1"] {
        assert_eq!(empty[metric].value(), perfect[metric].value());
        assert!(failed[metric].value() < empty[metric].value());
    }
}

#[test]
fn call_sites_match_by_overlap_and_penalize_extra_or_missing_sites() {
    let truth = [span(10, 16, None), span(30, 36, None)];
    let exact = output([span(10, 16, None)]);
    let wrong_extra = output([span(12, 14, None), span(50, 56, None)]);
    let exact_scores = score(Kind::CallSites, &truth, Some(&exact));
    let overlap_scores = score(Kind::CallSites, &truth, Some(&wrong_extra));
    assert_eq!(exact_scores["call_site_precision"].value(), 1.0);
    assert_eq!(exact_scores["call_site_recall"].value(), 0.5);
    assert_eq!(overlap_scores["call_site_precision"].value(), 0.5);
    assert_eq!(overlap_scores["call_site_recall"].value(), 0.5);
    assert!(exact_scores["call_site_f1"].value() > overlap_scores["call_site_f1"].value());
    let other_file = Span {
        path: "other.rs".into(),
        ..span(10, 16, None)
    };
    let elsewhere = score(Kind::CallSites, &truth, Some(&output([other_file])));
    assert_eq!(elsewhere["call_site_recall"].value(), 0.0);
}

#[test]
fn call_site_failures_score_zero_and_empty_matches_are_perfect() {
    let truth = [span(10, 16, None)];
    let failed = score(Kind::CallSites, &truth, None);
    let empty = score(Kind::CallSites, &[], Some(&output([])));
    let failed_empty = score(Kind::CallSites, &[], None);
    for metric in ["call_site_precision", "call_site_recall", "call_site_f1"] {
        assert_eq!(failed[metric].value(), 0.0);
        assert_eq!(empty[metric].value(), 1.0);
        assert_eq!(failed_empty[metric].value(), 0.0);
    }
}

#[test]
fn call_site_f1_is_the_harmonic_mean_of_precision_and_recall() {
    // Three of four returned spans match (P = 3/4); one of two truth spans is recalled (R = 1/2).
    let truth = [span(10, 16, None), span(30, 36, None)];
    let returned = output([
        span(10, 16, None),
        span(11, 12, None),
        span(13, 14, None),
        span(50, 56, None),
    ]);
    let scores = score(Kind::CallSites, &truth, Some(&returned));
    assert_eq!(scores["call_site_precision"].value(), 0.75);
    assert_eq!(scores["call_site_recall"].value(), 0.5);
    assert!((scores["call_site_f1"].value() - 0.6).abs() < 1e-12);
    let none = score(Kind::CallSites, &truth, Some(&output([span(50, 56, None)])));
    assert_eq!(none["call_site_f1"].value(), 0.0);
}
