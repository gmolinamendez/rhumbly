use crate::{EvalError, Kind, Query, corpus::Repository, queries::Relevant};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Location<'a> = (&'a str, usize, usize);
pub(super) type Groups<'a> = BTreeMap<String, BTreeSet<Location<'a>>>;

/// Orders targets by a seeded BLAKE3 hash, domain-separated per query kind, and keeps the first few.
pub(super) fn sample(
    repo: &Repository,
    groups: Groups<'_>,
    kind: Kind,
    tool: &str,
    version: &str,
    seed: u64,
    per_repo: usize,
) -> Result<Vec<Query>, EvalError> {
    let mut hasher = blake3::Hasher::new();
    hasher
        .update(&seed.to_le_bytes())
        .update(repo.id.as_bytes())
        .update(b"\0");
    if kind == Kind::CallSites {
        hasher.update(b"calls\0");
    }
    let mut ordered: Vec<_> = groups
        .into_iter()
        .map(|(target, spans)| {
            let hash = *hasher
                .clone()
                .update(target.as_bytes())
                .finalize()
                .as_bytes();
            (hash, target, spans)
        })
        .collect();
    ordered.sort_unstable_by(|left, right| (&left.0, &left.1).cmp(&(&right.0, &right.1)));
    ordered
        .into_iter()
        .take(per_repo)
        .enumerate()
        .map(|(index, (_, target, spans))| {
            let relevant = spans
                .into_iter()
                .map(|(path, start, end)| Relevant {
                    path: path.into(),
                    start_byte: Some(start),
                    end_byte: Some(end),
                    grade: 2,
                })
                .collect();
            let query =
                Query::generated(&repo.id, kind, index + 1, target, relevant, tool, version);
            query.validate()?;
            Ok(query)
        })
        .collect()
}
