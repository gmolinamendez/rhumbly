use crate::graph::escaped;
use rhumbly_core::Freshness;
use serde_json::Value;
use std::fmt::Write as _;

pub(super) fn render(mode: &str, freshness: Freshness, fields: &Value) -> String {
    let truncated = fields["truncated"].as_bool().unwrap_or(false);
    let mut text = format!(
        "graph: {mode}  {}  generation {}{}",
        freshness.as_str(),
        fields["generation"],
        if truncated { "  truncated" } else { "" },
    );
    if let Some(notes) = fields["coverage_notes"].as_array() {
        for note in notes {
            if let Some(roots) = note["roots"].as_array() {
                let _ = write!(
                    text,
                    "\ndependency_trees_excluded ({}=0) {}",
                    rhumbly_graph::INCLUDE_DEPENDENCIES_SETTING,
                    roots
                        .iter()
                        .filter_map(Value::as_str)
                        .map(escaped)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
    }
    match mode {
        "summary" => summary(&mut text, fields),
        "schema" => {
            write_counts(&mut text, "node kinds", &fields["node_kinds"]);
            write_counts(&mut text, "edge kinds", &fields["edge_kinds"]);
            for (label, key) in [
                ("Cypher labels", "labels"),
                ("Cypher relationship types", "relationship_types"),
            ] {
                if let Some(values) = fields[key].as_array() {
                    let _ = write!(
                        text,
                        "\n{label}: {}",
                        values
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
            }
        }
        "aggregate" => aggregate(&mut text, fields),
        "neighborhood" => neighborhood(&mut text, fields),
        "health" => {
            super::health::render(&mut text, fields);
            cycles(&mut text, fields);
        }
        "cycles" => cycles(&mut text, fields),
        _ => {}
    }
    text
}

fn summary(text: &mut String, fields: &Value) {
    let _ = write!(
        text,
        "\nnodes: {}  edges: {}",
        fields["total_nodes"], fields["total_edges"]
    );
    write_counts(text, "nodes_by_kind", &fields["nodes_by_kind"]);
    write_counts(text, "edges_by_kind", &fields["edges_by_kind"]);
    write_counts(text, "nodes_by_certainty", &fields["nodes_by_certainty"]);
    write_counts(text, "edges_by_certainty", &fields["edges_by_certainty"]);
    write_hotspots(text, "hotspot_files", &fields["hotspot_files"]);
    write_hotspots(text, "hotspot_modules", &fields["hotspot_modules"]);
}

fn write_counts(text: &mut String, label: &str, value: &Value) {
    let Some(map) = value.as_object().filter(|m| !m.is_empty()) else {
        return;
    };
    let _ = write!(text, "\n{label}:");
    for (key, count) in map {
        let _ = write!(text, " {}={count}", escaped(key));
    }
}

fn write_hotspots(text: &mut String, label: &str, value: &Value) {
    let Some(items) = value.as_array().filter(|a| !a.is_empty()) else {
        return;
    };
    let _ = write!(text, "\n{label} ({}):", items.len());
    for item in items {
        let path = item["path"].as_str().unwrap_or("-");
        let count = item["incident_edges"].as_u64().unwrap_or(0);
        let _ = write!(text, "\n  {} ({count})", escaped(path));
    }
}

fn aggregate(text: &mut String, fields: &Value) {
    if let Some(clusters) = fields["clusters"].as_object() {
        let _ = write!(text, "\nclusters ({}):", clusters.len());
        for (name, count) in clusters {
            let _ = write!(text, "\n  {}: {count}", escaped(name));
        }
    }
    if let Some(edges) = fields["edges"].as_array() {
        let _ = write!(text, "\nedges ({}):", edges.len());
        for edge in edges {
            let src = edge["source"].as_str().unwrap_or("-");
            let dst = edge["target"].as_str().unwrap_or("-");
            let kind = edge["kind"].as_str().unwrap_or("-");
            let certainty = edge["certainty"].as_str().unwrap_or("-");
            let count = edge["count"].as_u64().unwrap_or(0);
            let _ = write!(
                text,
                "\n  {} -[{kind} {certainty} x{count}]-> {}",
                escaped(src),
                escaped(dst)
            );
        }
    }
}

fn neighborhood(text: &mut String, fields: &Value) {
    let root = fields["node"].as_str().unwrap_or("-");
    let _ = write!(text, "\nnode: {}", escaped(root));
    if let Some(nodes) = fields["nodes"].as_array() {
        let _ = write!(text, "\nnodes ({}):", nodes.len());
        for node in nodes {
            let depth = node["depth"].as_u64().unwrap_or(0);
            let kind = node["kind"].as_str().unwrap_or("-");
            let id = node["id"].as_str().unwrap_or("-");
            let label = node["qualified_name"]
                .as_str()
                .or_else(|| node["name"].as_str())
                .unwrap_or("-");
            let certainty = node["certainty"].as_str().unwrap_or("-");
            let _ = write!(
                text,
                "\n  [d={depth}] {kind} {} ({})",
                escaped(id),
                escaped(label)
            );
            if let Some(path) = node["path"].as_str() {
                if let (Some(start), Some(end)) = (
                    node["byte_range"]["start"].as_u64(),
                    node["byte_range"]["end"].as_u64(),
                ) {
                    let _ = write!(text, " [{}:{start}..{end}]", escaped(path));
                } else {
                    let _ = write!(text, " [{}]", escaped(path));
                }
            }
            let _ = write!(text, " {certainty}");
        }
    }
}

fn cycles(text: &mut String, fields: &Value) {
    if let Some(cycles) = fields["cycles"].as_array() {
        let _ = write!(text, "\ncycles ({}):", cycles.len());
        for cycle in cycles {
            if let Some(ids) = cycle.as_array() {
                let path: Vec<String> = ids.iter().filter_map(Value::as_str).map(escaped).collect();
                let _ = write!(text, "\n  {}", path.join(" -> "));
            }
        }
    }
}
