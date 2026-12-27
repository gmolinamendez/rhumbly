use super::*;
use crate::{Kind, Span, metrics, pack};

const BUDGET: Budget = Budget {
    bytes: 100,
    timeout: Duration::from_secs(2),
};

fn observation(tool: &'static str, query: &str, status: Status, scores: Scores) -> Observation {
    Observation {
        tool,
        query: query.into(),
        cluster: format!("fixture:{query}"),
        kind: "context",
        languages: BTreeSet::from(["rust"]),
        tags: vec![],
        status,
        truncated: false,
        query_time: Some(Duration::from_millis(1)),
        scores,
    }
}

fn context_scores(end: usize, status: Status) -> Scores {
    let span = Span {
        path: "source.rs".into(),
        start_byte: 0,
        end_byte: end,
        enclosing_symbol: None,
    };
    let output = pack([span.clone()], BUDGET);
    metrics::score(
        Kind::Context,
        &[span],
        matches!(status, Status::Ok).then_some(&output),
    )
}

#[test]
fn aggregate_counts_failures_without_timing_them_or_scoring_unsupported_attempts() {
    let entries = [
        observation(
            "rhumbly",
            "short",
            Status::Ok,
            context_scores(1, Status::Ok),
        ),
        observation(
            "rhumbly",
            "long",
            Status::Timeout,
            context_scores(20, Status::Timeout),
        ),
        observation(
            "rhumbly",
            "unsupported",
            Status::Unsupported,
            context_scores(20, Status::Ok),
        ),
    ];
    let [success, failure, unsupported] = &entries;
    let aggregate = Aggregate::new(&[success, failure, unsupported]);
    assert_eq!(aggregate.failures, 1);
    assert_eq!(aggregate.truncated, 0);
    assert_eq!(aggregate.timeouts, 1);
    assert_eq!(aggregate.unsupported, 1);
    assert_eq!(
        aggregate.supported,
        aggregate.successes + aggregate.failures
    );
    assert_eq!(aggregate.latency_seconds.samples, aggregate.successes);

    let metric = &aggregate.metrics["context_byte_precision"];
    assert_eq!(metric.scored_queries, aggregate.supported);
    assert!(metric.micro < metric.macro_average);
}

#[test]
fn all_unsupported_comparisons_have_no_pairs_and_mark_clusters_insufficient() {
    let rhumbly = observation(
        "rhumbly",
        "shared",
        Status::Ok,
        context_scores(1, Status::Ok),
    );
    let baseline = observation(
        "ripgrep",
        "shared",
        Status::Unsupported,
        context_scores(1, Status::Ok),
    );
    let report = summarize(
        &[rhumbly, baseline],
        BUDGET,
        4,
        vec![],
        crate::rhumbly::Scope::Fixture.index_timeout(),
    );
    assert!(report.paired_bootstrap.rhumbly_minus_ripgrep.is_empty());
    assert!(report.paired_bootstrap.clusters_insufficient);
    assert!(report.tools["ripgrep"].overall.metrics.is_empty());
}

#[test]
fn a_failed_supported_baseline_still_participates_in_paired_comparison() {
    let rhumbly = observation(
        "rhumbly",
        "shared",
        Status::Ok,
        context_scores(1, Status::Ok),
    );
    let baseline = observation(
        "ripgrep",
        "shared",
        Status::Crash,
        context_scores(1, Status::Crash),
    );
    let report = summarize(
        &[rhumbly, baseline],
        BUDGET,
        4,
        vec![],
        crate::rhumbly::Scope::Fixture.index_timeout(),
    );
    let comparison = &report.paired_bootstrap.rhumbly_minus_ripgrep["context_byte_precision"];
    assert_eq!(comparison.clusters, 1);
    assert!(comparison.clusters_insufficient);
    assert_eq!(report.tools["ripgrep"].overall.crashes, 1);
}
