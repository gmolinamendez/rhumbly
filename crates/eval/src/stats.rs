//! Deterministic clustered, paired bootstrap of macro differences.
use serde::Serialize;
use std::collections::BTreeMap;

pub(crate) const ITERATIONS: usize = 10_000;
pub(crate) const MIN_CLUSTERS: usize = 10;

#[derive(Serialize)]
pub(crate) struct Comparison {
    paired_queries: usize,
    pub(crate) clusters: usize,
    pub(crate) clusters_insufficient: bool,
    mean_difference: Option<f64>,
    ci: Option<Interval>,
}

#[derive(Serialize)]
struct Interval {
    lower: f64,
    upper: f64,
}

pub(crate) fn paired(
    differences: impl IntoIterator<Item = (String, f64)>,
    seed: u64,
) -> Comparison {
    let mut clusters = BTreeMap::<String, (f64, usize)>::new();
    for (cluster, difference) in differences {
        let (total, count) = clusters.entry(cluster).or_default();
        *total += difference;
        *count += 1;
    }
    let clusters: Vec<_> = clusters.into_values().collect();
    let (total, paired_queries) = combine(clusters.iter().copied());
    let clusters_insufficient = clusters.len() < MIN_CLUSTERS;
    Comparison {
        paired_queries,
        clusters: clusters.len(),
        clusters_insufficient,
        mean_difference: (paired_queries > 0).then(|| total / paired_queries as f64),
        ci: (!clusters_insufficient)
            .then(|| interval(&clusters, seed))
            .flatten(),
    }
}

fn interval(clusters: &[(f64, usize)], seed: u64) -> Option<Interval> {
    let mut random = SplitMix64(seed);
    let mut samples = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let (difference, count) =
            combine((0..clusters.len()).map(|_| clusters[random.index(clusters.len())]));
        samples.push(difference / count as f64);
    }
    samples.sort_unstable_by(f64::total_cmp);
    Some(Interval {
        lower: percentile(&samples, 25, 1000)?,
        upper: percentile(&samples, 975, 1000)?,
    })
}

fn combine(values: impl Iterator<Item = (f64, usize)>) -> (f64, usize) {
    values.fold((0.0, 0), |(total, count), (add, size)| {
        (total + add, count + size)
    })
}

pub(crate) fn percentile(sorted: &[f64], part: usize, whole: usize) -> Option<f64> {
    sorted
        .get((sorted.len() * part).div_ceil(whole).saturating_sub(1))
        .copied()
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    fn index(&mut self, count: usize) -> usize {
        let bound = count as u64;
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let value = self.next();
            if value >= threshold {
                return (value % bound) as usize;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paired_intervals_distinguish_identical_tools_from_a_constant_gap() -> Result<(), &'static str>
    {
        let sample = |gap| (0..MIN_CLUSTERS).map(move |repo| (repo.to_string(), gap));
        let same = paired(sample(0.0), 17).ci.ok_or("missing interval")?;
        let gap = paired(sample(0.75), 17).ci.ok_or("missing interval")?;
        assert!(same.lower <= 0.0 && same.upper >= 0.0);
        assert!(gap.lower > same.upper);
        Ok(())
    }

    #[test]
    fn repeated_queries_in_one_cluster_cannot_produce_an_interval() {
        let comparison = paired((0..MIN_CLUSTERS).map(|_| ("same".into(), 0.2)), 19);
        assert!(comparison.ci.is_none());
        assert!(comparison.clusters_insufficient);
        assert_eq!(comparison.clusters, 1);
    }

    #[test]
    fn empty_bootstrap_has_no_estimate_or_interval() {
        let comparison = paired([], 17);
        assert!(comparison.ci.is_none());
        assert!(comparison.mean_difference.is_none());
        assert!(comparison.clusters_insufficient);
    }
}
