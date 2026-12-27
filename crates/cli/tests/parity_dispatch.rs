#![forbid(unsafe_code)]

use serde_json::Value;

mod runner {
    pub struct Fixture {
        pub expected: Expected,
        pub source: String,
    }

    pub struct Expected {
        pub source: String,
    }
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

fn offset(range: &Value, name: &str) -> Option<usize> {
    usize::try_from(range[name].as_u64()?).ok()
}

#[path = "parity/facts/graph.rs"]
mod graph;

#[test]
fn graph_probe_wrapper_uses_fixture_labels() {
    let fixture = runner::Fixture {
        expected: runner::Expected {
            source: "src/lib.rs".to_owned(),
        },
        source: "call\nleaf()\n".to_owned(),
    };
    let report = serde_json::json!({
        "results": [
            {"nodes":[{"name":"LocalWorker"},{"name":"Worker"}],"edges":[
                {"kind":"implements","path":"src/lib.rs","provenance":{"certainty":"candidate"}}
            ]},
            {"nodes":[{"name":"caller"},{"name":"leaf"}],"edges":[
                {"kind":"calls","path":"src/lib.rs","byte_range":{"start":5,"end":11},
                 "provenance":{"certainty":"verified_static"}}
            ]}
        ]
    });
    assert!(graph::graph_dispatch(
        &report,
        &fixture,
        "LocalWorker",
        "Worker"
    ));
    assert!(graph::graph_call(&report, &fixture, "caller", "leaf", 2));
}
