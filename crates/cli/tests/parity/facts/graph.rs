use super::{array, offset};
use crate::runner::Fixture;
use serde_json::Value;

pub(super) fn graph_call(
    report: &Value,
    fixture: &Fixture,
    from: &str,
    to: &str,
    line: usize,
) -> bool {
    array(report, "results").iter().any(|hit| {
        hit["nodes"][0]["name"] == from
            && hit["nodes"][1]["name"] == to
            && array(hit, "edges").iter().any(|edge| {
                edge["kind"] == "calls"
                    && edge["path"] == fixture.expected.source
                    && range_line(&fixture.source, &edge["byte_range"]) == Some(line)
                    && edge["provenance"]["certainty"] == "verified_static"
            })
    })
}

pub(super) fn graph_dispatch(
    report: &Value,
    fixture: &Fixture,
    implementation: &str,
    base: &str,
) -> bool {
    dispatch_evidence(report, &fixture.expected.source, implementation, base)
}

/// Conservative dispatch evidence: a candidate or inferred hierarchy edge from the
/// implementation to its base. A verified hierarchy edge anywhere in the results fails
/// the probe, because a static target is never proof of runtime dispatch.
fn dispatch_evidence(report: &Value, source: &str, implementation: &str, base: &str) -> bool {
    let mut conservative_hierarchy = false;
    for hit in array(report, "results") {
        let nodes = array(hit, "nodes");
        let source_node = nodes.first().unwrap_or(&Value::Null);
        let target_node = nodes.get(1).unwrap_or(&Value::Null);
        for edge in array(hit, "edges") {
            if !matches!(edge["kind"].as_str(), Some("implements" | "extends")) {
                continue;
            }
            match edge["provenance"]["certainty"].as_str() {
                Some("verified_static") => return false,
                Some("candidate" | "inferred") => {
                    conservative_hierarchy |= source_node["name"] == implementation
                        && target_node["name"] == base
                        && edge["path"] == source;
                }
                _ => {}
            }
        }
    }
    conservative_hierarchy
}

#[test]
fn graph_dispatch_rejects_any_verified_static_hierarchy_edge() {
    let candidate = serde_json::json!({"nodes":[{"name":"LocalWorker"},{"name":"Worker"}],"edges":[
        {"kind":"implements","path":"src.rs","provenance":{"certainty":"candidate"}}
    ]});
    assert!(dispatch_evidence(
        &serde_json::json!({"results":[candidate.clone()]}),
        "src.rs",
        "LocalWorker",
        "Worker"
    ));
    for verified in [
        serde_json::json!({"nodes":[{"name":"Child"},{"name":"Base"}],"edges":[
            {"kind":"extends","path":"other.rs","provenance":{"certainty":"verified_static"}}
        ]}),
        serde_json::json!({"nodes":[{"name":"LocalWorker"},{"name":"Worker"}],"edges":[
            {"kind":"implements","path":"src.rs","provenance":{"certainty":"verified_static"}}
        ]}),
    ] {
        assert!(!dispatch_evidence(
            &serde_json::json!({"results":[candidate.clone(), verified]}),
            "src.rs",
            "LocalWorker",
            "Worker"
        ));
    }
}

fn range_line(source: &str, range: &Value) -> Option<usize> {
    let prefix = source.get(..offset(range, "start")?)?;
    Some(prefix.lines().count() + usize::from(prefix.is_empty() || prefix.ends_with('\n')))
}
