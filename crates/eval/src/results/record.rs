//! Writes a raw query result and prepares its summary input.
use crate::{
    EvalError, Query, SIGNAL, Span,
    artifacts::{Raw, write_json},
    attempt::Attempt,
    metrics,
    summary::{Observation, Status},
};
use std::{collections::BTreeSet, path::Path, time::Duration};

pub(super) fn write(
    out: &Path,
    tool: &'static str,
    query: &Query,
    languages: BTreeSet<&'static str>,
    truth: &[Span],
    attempt: Attempt,
) -> Result<Observation, EvalError> {
    let raw = Raw {
        schema: "rhumbly.eval.raw.v1",
        signal: SIGNAL,
        tool,
        query,
        truth,
        status: attempt.status,
        detail: attempt.detail,
        query_seconds: attempt.elapsed.map(|time| time.as_secs_f64()),
        output: attempt.output,
    };
    let file = out
        .join("raw")
        .join(tool)
        .join(format!("{}.json", query.id));
    write_json(&file, &raw)?;
    Ok(observation(&raw, languages, attempt.elapsed))
}

fn observation(
    raw: &Raw<'_>,
    languages: BTreeSet<&'static str>,
    elapsed: Option<Duration>,
) -> Observation {
    let query = raw.query;
    let scope_kind = if query.fixture.is_some() {
        "fixture"
    } else {
        "repo"
    };
    Observation {
        tool: raw.tool,
        query: query.id.clone(),
        cluster: format!("{scope_kind}:{}", query.scope()),
        kind: query.kind.label(),
        languages,
        tags: query.tags.clone(),
        status: raw.status,
        truncated: raw
            .output
            .as_ref()
            .is_some_and(|output| !output.truncation_reasons.is_empty()),
        query_time: elapsed,
        scores: if matches!(raw.status, Status::Unsupported) {
            Default::default()
        } else {
            metrics::score(query.kind, raw.truth, raw.output.as_ref())
        },
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::{
        Budget,
        attempt::attempt,
        rhumbly::{Rhumbly, Scope},
        summary::summarize,
    };
    use serde_json::{Value, json, to_value};
    use std::fs;

    #[test]
    fn engine_truncation_is_recorded_counted_and_scored_as_returned() {
        let source_dir = tempfile::tempdir().expect("create workspace");
        let root = source_dir.path().canonicalize().expect("canonical root");
        let source = format!(
            "fn callee() {{}}\nfn first() {{\n{}}}\nfn last() {{ callee(); }}\n",
            "callee();\n".repeat(600)
        );
        fs::write(root.join("lib.rs"), &source).expect("write source");
        let rhumbly = Rhumbly(&root);
        rhumbly.index(Scope::Fixture).expect("index workspace");

        let artifacts = tempfile::tempdir().expect("create artifact directory");
        let out = artifacts.path();
        fs::create_dir_all(out.join("raw/rhumbly")).expect("create raw output directory");
        let budget = Budget {
            bytes: rhumbly_search::MAX_BUDGET_BYTES,
            timeout: Duration::from_secs(10),
        };
        let mut observations = Vec::new();
        for (kind, metric) in [
            ("callers", "callers_recall"),
            ("call_sites", "call_site_recall"),
        ] {
            let query: Query = serde_json::from_value(json!({
                "id": kind, "suite": "dev", "fixture": "sample", "task": "Find calls to callee",
                "kind": kind, "target": "callee", "tags": [], "relevant": [],
                "truth": {"source": "manual", "author": "tester", "adjudicated": false}
            }))
            .expect("parse query");
            let truth = [
                (source.find("callee();").expect("first call"), "first"),
                (source.rfind("callee();").expect("last call"), "last"),
            ]
            .map(|(start_byte, symbol)| Span {
                path: "lib.rs".into(),
                start_byte,
                end_byte: start_byte + "callee".len(),
                enclosing_symbol: Some(symbol.into()),
            });
            let observation = write(
                out,
                "rhumbly",
                &query,
                BTreeSet::from(["rust"]),
                &truth,
                attempt(&rhumbly, &query, budget),
            )
            .expect("write raw result");
            let raw: Value = serde_json::from_slice(
                &fs::read(out.join("raw/rhumbly").join(format!("{kind}.json"))).expect("read raw"),
            )
            .expect("parse raw result");
            assert_eq!(raw["status"], "ok");
            assert_eq!(raw["output"]["truncation_reasons"], json!(["budget"]));
            assert_eq!(observation.scores[metric].numerator, 1);
            assert_eq!(observation.scores[metric].denominator, 2);
            observations.push(observation);
        }
        let summary = summarize(
            &observations,
            budget,
            42,
            vec![],
            Scope::Fixture.index_timeout(),
        );
        let summary = to_value(summary).expect("serialize summary");
        let rhumbly = &summary["tools"]["rhumbly"];
        assert_eq!(rhumbly["overall"]["truncated"], 2);
        assert_eq!(rhumbly["overall"]["failures"], 0);
        assert_eq!(rhumbly["by_kind"]["callers"]["truncated"], 1);
        assert_eq!(rhumbly["by_kind"]["call_sites"]["truncated"], 1);
        assert_eq!(rhumbly["by_language"]["rust"]["truncated"], 2);
    }
}
