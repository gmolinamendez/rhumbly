use crate::config::Expected;
use anyhow::{Result, ensure};
use serde_json::Value;

const VERIFIED: &str = "verified_static";

pub fn validate(id: &str, expected: &Expected, source: &str, report: &Value) -> Result<()> {
    let site = |hit: &Value| {
        hit["kind"] == "call"
            && hit["line"] == expected.call_line
            && hit["column"] == expected.call_column
            && grounded_name(source, &expected.source, hit, &expected.symbol)
    };
    let definition = |hit: &Value| {
        hit["line"] == expected.definition_line
            && grounded_name(source, &expected.source, hit, &expected.symbol)
    };
    let caller = |hit: &Value, call: &Value| {
        grounded_name(source, &expected.source, hit, &expected.caller)
            && span(&hit["byte_range"])
                .zip(span(&call["byte_range"]))
                .is_some_and(|(caller, call)| caller.start <= call.start && call.end <= caller.end)
    };
    let verified_definition = |hit: &Value| {
        entries(&hit["targets"])
            .any(|target| verified_scip(target, "resolver") && definition(&target["definition"]))
    };
    let matched = entries(&report["results"]).any(|hit| match id {
        "rhumbly.verified_refs" => site(hit) && verified_scip(&hit["provenance"], "extractor"),
        "rhumbly.verified_callers" => entries(&hit["links"]).any(|link| {
            verified_scip(link, "resolver")
                && link["depth"] == 1
                && site(&link["site"])
                && caller(&hit["caller"], &link["site"])
                && definition(&link["target"])
        }),
        "rhumbly.verified_definition" => site(&hit["site"]) && verified_definition(hit),
        "rhumbly.verified_callees" => {
            hit["certainty"] == VERIFIED
                && site(&hit["site"])
                && caller(&hit["definition"], &hit["site"])
                && verified_definition(hit)
        }
        _ => false,
    });
    ensure!(
        matched,
        "{} did not return verified evidence for {}:{} ({} → {}, definition line {})",
        id,
        expected.source,
        expected.call_line,
        expected.caller,
        expected.symbol,
        expected.definition_line
    );
    Ok(())
}

fn verified_scip(evidence: &Value, extractor_field: &str) -> bool {
    evidence["certainty"] == VERIFIED
        && evidence[extractor_field]
            .as_str()
            .is_some_and(|extractor| extractor.starts_with("rhumbly.scip."))
}

fn grounded_name(source: &str, path: &str, hit: &Value, name: &str) -> bool {
    if hit["path"] != path || hit["name"] != name {
        return false;
    }
    let Some((name_range, range)) = span(&hit["name_range"]).zip(span(&hit["byte_range"])) else {
        return false;
    };
    let Some(prefix) = source.get(..name_range.start) else {
        return false;
    };
    let line = prefix.bytes().filter(|&byte| byte == b'\n').count() + 1;
    let column = prefix.rsplit('\n').next().map_or(1, |tail| tail.len() + 1);
    range.start <= name_range.start
        && name_range.end <= range.end
        && source.get(range).is_some()
        && source.get(name_range) == Some(name)
        && hit["line"] == line
        && hit["column"] == column
}

fn span(value: &Value) -> Option<std::ops::Range<usize>> {
    let start = value["start"].as_u64()?.try_into().ok()?;
    let end = value["end"].as_u64()?.try_into().ok()?;
    (start < end).then_some(start..end)
}

fn entries(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
