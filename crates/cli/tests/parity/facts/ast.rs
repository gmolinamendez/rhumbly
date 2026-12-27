use super::{Fixture, Value, array, grounded_slice};

pub(super) fn ast_fixture_function(report: &Value, fixture: &Fixture) -> bool {
    let expected_kind = fixture
        .expected
        .ast_query
        .trim_start_matches('(')
        .split_whitespace()
        .next()
        .unwrap_or_default();
    let name_kind = if fixture.language == "php" {
        "name"
    } else {
        "identifier"
    };
    let nodes = array(report, "nodes");
    nodes.iter().enumerate().any(|(index, node)| {
        if node["kind"] != expected_kind || node["named"] != true {
            return false;
        }
        let depth = node["depth"].as_u64().unwrap_or_default();
        nodes[index + 1..]
            .iter()
            .take_while(|child| child["depth"].as_u64().is_some_and(|d| d > depth))
            .any(|child| {
                child["depth"] == depth + 1
                    && child["field"] == "name"
                    && child["kind"] == name_kind
                    && grounded_slice(
                        &fixture.source,
                        &serde_json::json!({
                            "start": child["start_byte"], "end": child["end_byte"]
                        }),
                    ) == Some(fixture.expected.symbol.as_str())
            })
    })
}
