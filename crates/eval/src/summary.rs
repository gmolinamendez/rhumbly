//! Aggregate summaries, breakdowns, and matched comparisons.
use crate::{Budget, SIGNAL, metrics::Scores, stats};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Ok,
    Unsupported,
    Timeout,
    Crash,
    Error,
}

pub(crate) struct Observation {
    pub(crate) tool: &'static str,
    pub(crate) query: String,
    pub(crate) cluster: String,
    pub(crate) kind: &'static str,
    pub(crate) languages: BTreeSet<&'static str>,
    pub(crate) tags: Vec<String>,
    pub(crate) status: Status,
    pub(crate) truncated: bool,
    pub(crate) query_time: Option<Duration>,
    pub(crate) scores: Scores,
}

#[derive(Serialize)]
pub(crate) struct IndexTime {
    pub(crate) fixture: String,
    /// An index generation already existed in the root before indexing.
    pub(crate) warm: bool,
    pub(crate) elapsed_seconds: f64,
    pub(crate) status: Status,
}

#[derive(Serialize)]
pub(crate) struct Summary {
    schema: &'static str,
    signal: &'static str,
    suite: &'static str,
    budget_bytes: usize,
    timeout_seconds: f64,
    index_timeout_seconds: f64,
    seed: u64,
    tools: BTreeMap<&'static str, ToolSummary>,
    index_times: Vec<IndexTime>,
    paired_bootstrap: Bootstrap,
}

#[derive(Serialize)]
struct ToolSummary {
    overall: Aggregate,
    by_kind: BTreeMap<String, Aggregate>,
    by_language: BTreeMap<String, Aggregate>,
    by_tag: BTreeMap<String, Aggregate>,
}

#[derive(Serialize)]
struct Aggregate {
    queries: usize,
    supported: usize,
    unsupported: usize,
    coverage: f64,
    successes: usize,
    failures: usize,
    truncated: usize,
    errors: usize,
    timeouts: usize,
    crashes: usize,
    latency_seconds: Latency,
    metrics: BTreeMap<&'static str, Averages>,
}

#[derive(Serialize)]
struct Latency {
    samples: usize,
    p50: Option<f64>,
    p95: Option<f64>,
    p99: Option<f64>,
}

#[derive(Default, Serialize)]
struct Averages {
    numerator: usize,
    denominator: usize,
    scored_queries: usize,
    micro: Option<f64>,
    #[serde(skip)]
    sum: f64,
    macro_average: Option<f64>,
}

#[derive(Serialize)]
struct Bootstrap {
    iterations: usize,
    confidence_level: f64,
    method: &'static str,
    min_clusters: usize,
    clusters: usize,
    clusters_insufficient: bool,
    rhumbly_minus_ripgrep: BTreeMap<&'static str, stats::Comparison>,
}

pub(crate) fn summarize(
    observations: &[Observation],
    budget: Budget,
    seed: u64,
    index_times: Vec<IndexTime>,
    index_timeout: Duration,
) -> Summary {
    let mut tools = BTreeMap::<_, Vec<_>>::new();
    for observation in observations {
        tools.entry(observation.tool).or_default().push(observation);
    }
    let paired = match (tools.get("rhumbly"), tools.get("ripgrep")) {
        (Some(rhumbly), Some(ripgrep)) => compare(rhumbly, ripgrep, seed),
        _ => BTreeMap::new(),
    };
    Summary {
        schema: "rhumbly.eval.summary.v1",
        signal: SIGNAL,
        suite: "dev",
        budget_bytes: budget.bytes,
        timeout_seconds: budget.timeout.as_secs_f64(),
        index_timeout_seconds: index_timeout.as_secs_f64(),
        seed,
        tools: tools
            .into_iter()
            .map(|(name, entries)| (name, ToolSummary::new(&entries)))
            .collect(),
        index_times,
        paired_bootstrap: Bootstrap {
            iterations: stats::ITERATIONS,
            confidence_level: 0.95,
            method: "paired_macro_difference_clustered_by_fixture_or_repo",
            min_clusters: stats::MIN_CLUSTERS,
            clusters: paired
                .values()
                .map(|comparison| comparison.clusters)
                .max()
                .unwrap_or_default(),
            clusters_insufficient: paired.is_empty()
                || paired
                    .values()
                    .any(|comparison| comparison.clusters_insufficient),
            rhumbly_minus_ripgrep: paired,
        },
    }
}

impl ToolSummary {
    fn new(entries: &[&Observation]) -> Self {
        let mut kinds = BTreeMap::<_, Vec<_>>::new();
        let mut languages = BTreeMap::<_, Vec<_>>::new();
        let mut tags = BTreeMap::<_, Vec<_>>::new();
        for &entry in entries {
            kinds.entry(entry.kind.to_owned()).or_default().push(entry);
            for language in &entry.languages {
                languages
                    .entry((*language).to_owned())
                    .or_default()
                    .push(entry);
            }
            for tag in entry.tags.iter().collect::<BTreeSet<_>>() {
                tags.entry(tag.clone()).or_default().push(entry);
            }
        }
        Self {
            overall: Aggregate::new(entries),
            by_kind: breakdown(kinds),
            by_language: breakdown(languages),
            by_tag: breakdown(tags),
        }
    }
}

fn breakdown(groups: BTreeMap<String, Vec<&Observation>>) -> BTreeMap<String, Aggregate> {
    groups
        .into_iter()
        .map(|(name, entries)| (name, Aggregate::new(&entries)))
        .collect()
}

impl Aggregate {
    fn new(entries: &[&Observation]) -> Self {
        let mut metrics = BTreeMap::<_, Averages>::new();
        let mut latencies = Vec::new();
        let (mut successes, mut errors, mut timeouts, mut crashes, mut unsupported) =
            (0, 0, 0, 0, 0);
        for entry in entries {
            match entry.status {
                Status::Ok => {
                    successes += 1;
                    latencies.extend(entry.query_time.map(|time| time.as_secs_f64()));
                }
                Status::Error => errors += 1,
                Status::Timeout => timeouts += 1,
                Status::Crash => crashes += 1,
                Status::Unsupported => {
                    unsupported += 1;
                    continue;
                }
            }
            for (&name, &score) in &entry.scores {
                metrics.entry(name).or_default().add(score);
            }
        }
        metrics.values_mut().for_each(Averages::finish);
        let supported = entries.len() - unsupported;
        Self {
            queries: entries.len(),
            supported,
            unsupported,
            coverage: supported as f64 / entries.len() as f64,
            successes,
            failures: errors + timeouts + crashes,
            truncated: entries.iter().filter(|entry| entry.truncated).count(),
            errors,
            timeouts,
            crashes,
            latency_seconds: Latency::new(latencies),
            metrics,
        }
    }
}

impl Averages {
    fn add(&mut self, score: crate::metrics::Ratio) {
        self.numerator += score.numerator;
        self.denominator += score.denominator;
        self.sum += score.value();
        self.scored_queries += 1;
    }

    fn finish(&mut self) {
        self.macro_average =
            (self.scored_queries != 0).then(|| self.sum / self.scored_queries as f64);
        self.micro = (self.denominator != 0)
            .then(|| self.numerator as f64 / self.denominator as f64)
            .or(self.macro_average);
    }
}

impl Latency {
    fn new(mut samples: Vec<f64>) -> Self {
        samples.sort_unstable_by(f64::total_cmp);
        Self {
            samples: samples.len(),
            p50: stats::percentile(&samples, 50, 100),
            p95: stats::percentile(&samples, 95, 100),
            p99: stats::percentile(&samples, 99, 100),
        }
    }
}

fn compare(
    rhumbly: &[&Observation],
    ripgrep: &[&Observation],
    seed: u64,
) -> BTreeMap<&'static str, stats::Comparison> {
    let baseline: BTreeMap<_, _> = ripgrep
        .iter()
        .map(|entry| (entry.query.as_str(), *entry))
        .collect();
    let mut differences = BTreeMap::<_, Vec<_>>::new();
    for entry in rhumbly {
        if matches!(entry.status, Status::Unsupported) {
            continue;
        }
        let Some(other) = baseline.get(entry.query.as_str()) else {
            continue;
        };
        if matches!(other.status, Status::Unsupported) {
            continue;
        }
        for (&metric, score) in &entry.scores {
            let Some(right) = other.scores.get(metric) else {
                continue;
            };
            differences
                .entry(metric)
                .or_default()
                .push((entry.cluster.clone(), score.value() - right.value()));
        }
    }
    differences
        .into_iter()
        .map(|(metric, samples)| (metric, stats::paired(samples, seed)))
        .collect()
}

#[cfg(test)]
mod tests;
