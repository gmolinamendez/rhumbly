use super::{
    Bindings, Evaluation, Evidence, OutputRow, Pattern, QueryEdge, QueryMatch, QueryNode, Range,
};
use proptest::prelude::*;
use rhumbly_core::{Certainty, ContentHash, RelativePath, SymbolKind};
use serde_json::{Value, json};

fn fixture(name: &str, certainty: Certainty) -> Result<QueryMatch, Box<dyn std::error::Error>> {
    let evidence = Evidence {
        revision: None,
        file_hash: Some(ContentHash::new([7; 32])),
        extractor: "fixture".to_owned(),
        certainty,
    };
    let path = RelativePath::new("src/main.rs")?;
    let node = |alias: &str, name: &str| QueryNode {
        alias: alias.to_owned(),
        name: name.to_owned(),
        category: None,
        target: None,
        qualified_name: format!("module.{name}"),
        kind: SymbolKind::Function.into(),
        language: "rust",
        path: Some(path.clone()),
        byte_range: Some(Range { start: 0, end: 10 }),
        provenance: Evidence {
            certainty: Certainty::Explicit,
            ..evidence.clone()
        },
    };
    Ok(QueryMatch {
        nodes: vec![node("a", "root"), node("b", name)],
        edges: vec![QueryEdge {
            kind: super::EdgeKind::Calls,
            path,
            byte_range: Range { start: 2, end: 4 },
            provenance: evidence,
            resolution: "fixture",
            resolver: "fixture",
            reversed: false,
        }],
    })
}

fn bindings(path: &QueryMatch) -> Bindings<'_> {
    Bindings {
        path,
        boundaries: &[0, 1],
        variable: &[false],
    }
}

#[test]
fn filter_precedence_strings_and_rank() -> Result<(), Box<dyn std::error::Error>> {
    let head = "MATCH (a)-[r:calls]->(b) WHERE ";
    let path = fixture("loadConfig", Certainty::Inferred)?;
    let bindings = bindings(&path);
    for (predicate, expected) in [
        (
            "a.name = 'root' OR b.name = 'bad' AND r.certainty > 'explicit'",
            true,
        ),
        (
            "(a.name = 'root' OR b.name = 'bad') AND r.certainty > 'explicit'",
            false,
        ),
        (
            "NOT (b.name != 'loadConfig' OR r.certainty < 'inferred')",
            true,
        ),
        (
            "b.name STARTS WITH 'load' AND b.name ENDS WITH 'Config' AND b.path CONTAINS '/' AND b.language IN ['go', 'rust']",
            true,
        ),
        (
            "r.certainty <= 'inferred' AND r.kind = 'calls' AND r.path = 'src/main.rs'",
            true,
        ),
    ] {
        assert_eq!(
            Pattern::parse(&format!("{head}{predicate}"))?.matches(&bindings),
            expected,
            "{predicate}"
        );
    }
    assert!(
        Pattern::parse("MATCH (a)-[r:calls]->(b) WHERE b.name =~ '^load[A-Z].*$'")?
            .matches(&bindings)
    );
    assert!(
        !Pattern::parse("MATCH (a)-[r:calls]->(b) WHERE b.name =~ '^other.*'")?.matches(&bindings)
    );
    Ok(())
}

#[test]
fn collect_and_collect_distinct_preserve_order_and_handle_empty()
-> Result<(), Box<dyn std::error::Error>> {
    let query = Pattern::parse(
        "MATCH (a)-[r:calls]->(b) RETURN r.certainty AS strength, COLLECT(b.name) AS all_names, COLLECT(DISTINCT b.name) AS uniq_names ORDER BY strength",
    )?;
    let mut evaluator = Evaluation::default();
    for (name, certainty) in [
        ("one", Certainty::Candidate),
        ("one", Certainty::Candidate),
        ("two", Certainty::Candidate),
        ("three", Certainty::Explicit),
    ] {
        let path = fixture(name, certainty)?;
        assert!(evaluator.collect(&query, &bindings(&path)));
    }
    let rows: Vec<_> = evaluator
        .finish(&query)
        .map(|row| match row {
            OutputRow::Projected(row) => json!(row),
            OutputRow::Path(_) => Value::Null,
        })
        .collect();
    assert_eq!(
        rows,
        [
            json!({"strength": "candidate", "all_names": ["one", "one", "two"], "uniq_names": ["one", "two"]}),
            json!({"strength": "explicit", "all_names": ["three"], "uniq_names": ["three"]}),
        ]
    );

    let empty_query =
        Pattern::parse("MATCH (a)-[r:calls]->(b) RETURN COUNT(*) AS n, COLLECT(b.name) AS names")?;
    let empty_rows: Vec<_> = Evaluation::default()
        .finish(&empty_query)
        .map(|row| match row {
            OutputRow::Projected(row) => json!(row),
            OutputRow::Path(_) => Value::Null,
        })
        .collect();
    assert_eq!(empty_rows, [json!({"n": 0, "names": []})]);
    Ok(())
}

#[test]
fn grouped_counts_and_order() -> Result<(), Box<dyn std::error::Error>> {
    let query = Pattern::parse(
        "MATCH (a)-[r:calls]->(b) RETURN r.certainty AS strength, COUNT(*) AS sites,          COUNT(b.name) AS names, COUNT(DISTINCT b.name) AS unique_names ORDER BY sites DESC, strength DESC LIMIT 8",
    )?;
    let mut evaluator = Evaluation::default();
    for (name, certainty) in [
        ("one", Certainty::Candidate),
        ("one", Certainty::Candidate),
        ("two", Certainty::Candidate),
        ("three", Certainty::Inferred),
        ("four", Certainty::Explicit),
    ] {
        let path = fixture(name, certainty)?;
        assert!(evaluator.collect(&query, &bindings(&path)));
    }
    let rows: Vec<_> = evaluator
        .finish(&query)
        .map(|row| match row {
            OutputRow::Projected(row) => json!(row),
            OutputRow::Path(_) => Value::Null,
        })
        .collect();
    assert_eq!(
        rows,
        [
            json!({"strength":"candidate","sites":3,"names":3,"unique_names":2}),
            json!({"strength":"explicit","sites":1,"names":1,"unique_names":1}),
            json!({"strength":"inferred","sites":1,"names":1,"unique_names":1}),
        ]
    );
    assert_eq!(query.limit(4), 4);
    Ok(())
}

#[test]
fn memory_cap_latches_and_freezes_existing_count_groups() -> Result<(), Box<dyn std::error::Error>>
{
    let query =
        Pattern::parse("MATCH (a)-[r:calls]->(b) RETURN r.certainty AS strength, COUNT(*) AS n")?;
    let mut evaluator = Evaluation::default();
    let first = fixture("alpha", Certainty::Candidate)?;
    assert!(evaluator.collect(&query, &bindings(&first)));

    // Exhaust the 16 MiB cap so a new group triggers query_memory_cap.
    evaluator.set_used_for_test(16 * 1024 * 1024);
    let overflow = fixture("beta", Certainty::Inferred)?;
    assert!(!evaluator.collect(&query, &bindings(&overflow)));

    // Existing group with zero additional memory cost must stay frozen after cap trips.
    assert!(!evaluator.collect(&query, &bindings(&first)));

    let rows: Vec<Value> = evaluator
        .finish(&query)
        .map(|row| match row {
            OutputRow::Projected(row) => Value::Object(row.into_iter().collect()),
            OutputRow::Path(_) => Value::Null,
        })
        .collect();
    assert_eq!(rows, [json!({"strength": "candidate", "n": 1})]);
    Ok(())
}

proptest! {
    #[test]
    fn distinct_and_order_match_a_sorted_set(names in proptest::collection::vec("[a-z]{1,8}", 0..30)) {
        let query = Pattern::parse("MATCH (a)-[r:calls]->(b) RETURN DISTINCT b.name AS name ORDER BY name DESC")
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        let mut evaluator = Evaluation::default();
        for name in &names {
            let path = fixture(name, Certainty::Candidate).map_err(|error| TestCaseError::fail(error.to_string()))?;
            prop_assert!(evaluator.collect(&query, &bindings(&path)));
        }
        let expected: Vec<_> = names.into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().rev().map(Value::String).collect();
        let actual: Vec<_> = evaluator.finish(&query).map(|row| match row {
            OutputRow::Projected(mut row) => row.remove("name").unwrap_or_default(),
            OutputRow::Path(_) => Value::Null,
        }).collect();
        prop_assert_eq!(actual, expected);
    }
}
