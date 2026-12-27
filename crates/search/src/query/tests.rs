use super::pattern::*;
use crate::MAX_PATTERN_BYTES;
use proptest::prelude::*;

proptest! {
    #[test]
    fn arbitrary_patterns_obey_parser_bounds(input in any::<String>(), padding in 0..=4200usize) {
        for input in [input.clone(), format!("(a:symbol {{name: {}}}){}", serde_json::to_string(&input).map_err(|error| TestCaseError::fail(error.to_string()))?, " ".repeat(padding))] {
            let parsed = Pattern::parse(&input);
            if input.len() > MAX_PATTERN_BYTES {
                prop_assert!(matches!(parsed, Err(ParseError::TooLong)));
            } else if let Ok(pattern) = parsed {
                let Some(Stage::Match { patterns, .. }) = pattern.stages.first() else {
                    return Err(TestCaseError::fail("expected MATCH"));
                };
                let chain = &patterns[0];
                prop_assert!(chain.hops.len() <= MAX_HOPS);
                for node in std::iter::once(&chain.first).chain(chain.hops.iter().map(|(_, node)| node)) {
                    prop_assert!(node.alias.len() <= MAX_ALIAS_BYTES);
                    for value in node.name.iter().chain(&node.path) {
                        prop_assert!(value.len() <= MAX_FILTER_BYTES);
                    }
                }
            }
        }
    }
}

#[test]
fn rejects_unknown_properties_depth_and_edges() {
    assert!(matches!(
        Pattern::parse("(a:symbol) RETURN a.unknown"),
        Err(ParseError::Syntax { .. })
    ));
    assert!(matches!(
        Pattern::parse("(a:symbol)-[:uses]->(b:symbol)"),
        Err(ParseError::Syntax { .. })
    ));
    assert!(matches!(
        Pattern::parse(
            "(a:symbol)-[:calls]->(b:symbol)-[:calls]->(c:symbol)-[:calls]->(d:symbol)-[:calls]->(e:symbol)"
        ),
        Err(ParseError::TooDeep)
    ));
}

#[test]
fn literal_glob_segments_do_not_overlap() {
    assert!(glob("src/**/par*e.λ", "src/one/parse.λ"));
    assert!(!glob("ab*b", "ab"));
    assert!(!glob("a?b", "acb"));
    assert!(glob("a?b", "a?b"));
}

#[test]
fn parses_directions_bounds_and_languages() -> Result<(), ParseError> {
    for language in rhumbly_core::Language::ALL {
        let query = format!(
            "mAtCh (a:symbol {{language:'{}'}})<-[r:calls*..4]-(b:symbol)-[:calls*2]-(c:symbol)-[:calls*]->(d:symbol)",
            language.as_str()
        );
        let pattern = Pattern::parse(&query)?;
        let Stage::Match { patterns, .. } = &pattern.stages[0] else {
            return Err(ParseError::TooManyPatterns);
        };
        let chain = &patterns[0];
        assert_eq!(chain.first.language, Some(language));
        let hops: Vec<_> = chain
            .hops
            .iter()
            .map(|(hop, _)| (hop.direction, hop.min, hop.max))
            .collect();
        assert_eq!(
            hops,
            [
                (Direction::Incoming, 1, 4),
                (Direction::Undirected, 2, 2),
                (Direction::Outgoing, 1, 5),
            ]
        );
    }
    Ok(())
}

#[test]
fn rejects_invalid_clauses_and_bounds() {
    for query in [
        "MATCH (a:unknown)",
        "(a:symbol)-[:calls*0]->(b:symbol)",
        "(a:symbol)-[:calls*1..6]->(b:symbol)",
        "(a:symbol)-[:calls*4..2]->(b:symbol)",
        "(a:symbol)<-[:calls]->(b:symbol)",
        "(a:symbol)-[a:calls]->(b:symbol)",
        "(a:symbol) WHERE a.name > 'a'",
        "(a:symbol)-[r:calls]->(b:symbol) WHERE r.certainty > 'unknown'",
        "(a:symbol) WHERE a.name IN ['first',]",
        "(a:symbol) WHERE a.name CONTAINS 'unfinished",
        "(a:symbol) RETURN COUNT(DISTINCT *)",
        "(a:symbol) RETURN a.name AS x, a.path AS x",
        "(a:symbol) RETURN a LIMIT 184467440737095516160",
        "(a:symbol) RETURN a LIMIT -1",
        "(a:symbol) ORDER BY a.name WHERE a.name = 'bad'",
        "(a:symbol) RETURN a; DELETE a",
        "MATCH (a:symbol) WITH a.name RETURN a",
        "MATCH (a:symbol) WITH a",
        "MATCH (a:symbol) WITH a.name AS x MATCH (x)-[:calls]->(y) RETURN y",
    ] {
        assert!(Pattern::parse(query).is_err(), "{query}");
    }
}

#[test]
fn parses_expanded_labels_edges_regex_multi_match_optional_with_and_collect()
-> Result<(), ParseError> {
    for label in ["file", "package", "route", "service", "symbol"] {
        let query = format!("MATCH (n:{label}) RETURN n.name");
        Pattern::parse(&query)?;
    }

    for edge in [
        "defines",
        "depends_on",
        "tests",
        "exposes_route",
        "references",
        "imports",
    ] {
        let query = format!("MATCH (a)-[:{edge}]->(b) RETURN a, b");
        Pattern::parse(&query)?;
    }
    Pattern::parse("MATCH (a:symbol) WHERE a.name =~ '^get_.*' RETURN a.name")?;
    Pattern::parse(
        "MATCH (a:symbol)-[:calls]->(b:symbol), (b)-[:calls]->(c:symbol) RETURN a.name, c.name",
    )?;
    Pattern::parse(
        "MATCH (a:symbol) MATCH (a)-[:calls]->(b:symbol) OPTIONAL MATCH (b)-[:calls]->(c:symbol) WHERE c.name != 'skip' RETURN a.name, c.name",
    )?;
    Pattern::parse(
        "MATCH (a:symbol)-[:calls]->(b:symbol) WITH a, COUNT(b) AS deg, COLLECT(DISTINCT b.name) AS callees WHERE deg >= 1 MATCH (a)-[:calls]->(c:symbol) RETURN a.name, deg, callees, COLLECT(c.name) AS cnames ORDER BY deg DESC LIMIT 5",
    )?;
    assert!(matches!(
        Pattern::parse("MATCH (a:symbol) WHERE a.name =~ '(unclosed' RETURN a"),
        Err(ParseError::InvalidRegex(_))
    ));
    // Oversized regex (> 1 MiB compiled NFA/DFA limit) is rejected cleanly.
    let huge_regex = format!("^({})$", vec!["alpha_beta_gamma"; 10000].join("|"));
    if huge_regex.len() <= MAX_PATTERN_BYTES {
        assert!(matches!(
            Pattern::parse(&format!(
                "MATCH (a:symbol) WHERE a.name =~ '{huge_regex}' RETURN a"
            )),
            Err(ParseError::InvalidRegex(_))
        ));
    }
    Ok(())
}

#[test]
fn capitalized_labels_alias_symbol_kinds_and_package_nodes() -> Result<(), ParseError> {
    for (label, kind) in [
        ("Function", rhumbly_core::SymbolKind::Function),
        ("Method", rhumbly_core::SymbolKind::Method),
        ("Class", rhumbly_core::SymbolKind::Class),
        ("Interface", rhumbly_core::SymbolKind::Interface),
        ("Struct", rhumbly_core::SymbolKind::Struct),
        ("Enum", rhumbly_core::SymbolKind::Enum),
        ("Trait", rhumbly_core::SymbolKind::Trait),
    ] {
        let query = Pattern::parse(&format!("MATCH (n:{label}) RETURN n"))?;
        let Stage::Match { patterns, .. } = &query.stages[0] else {
            return Err(ParseError::TooManyPatterns);
        };
        assert_eq!(
            patterns[0].first.label,
            Some(rhumbly_graph::NodeKind::Symbol)
        );
        assert_eq!(patterns[0].first.kind, Some(kind));
    }
    for label in ["File", "Module", "Package"] {
        Pattern::parse(&format!("MATCH (n:{label}) RETURN n"))?;
    }
    Ok(())
}

proptest! {
    #[test]
    fn variable_lengths_are_accepted_exactly_within_bounds(min in 0..10usize, max in 0..10usize) {
        let input = format!("MATCH (a)-[:calls*{min}..{max}]->(b) RETURN b");
        prop_assert_eq!(Pattern::parse(&input).is_ok(), (1..=5).contains(&min) && (min..=5).contains(&max));
    }
}
