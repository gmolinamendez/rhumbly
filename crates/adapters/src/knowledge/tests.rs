#![allow(clippy::expect_used)]

use super::{KnowledgeKind, KnowledgeLimits, extract};
use proptest::prelude::*;
use rhumbly_core::Certainty;

const PATHS: &[&str] = &[
    "doc.md",
    "api.yaml",
    "api.json",
    "schema.graphql",
    "schema.gql",
    "api.proto",
    "migration.sql",
    "config.toml",
    "config.yml",
    "config.json",
];

#[test]
fn extracts_declared_items_from_each_supported_format() {
    use KnowledgeKind::*;

    let fixtures: &[(&str, &str, &str, &[KnowledgeKind])] = &[
        (
            "docs/decisions/001.md",
            "# Decision\n## Detail\nUse `Cache::refresh`.\n",
            "markdown",
            &[Adr, Heading, Citation],
        ),
        (
            "api.yaml",
            "openapi: 3.0.0\npaths:\n  /items:\n    get: {}\ncomponents:\n  schemas:\n    Item: {}\n",
            "openapi",
            &[ApiPath, ApiOperation, Schema],
        ),
        (
            "api.json",
            r#"{"swagger":"2.0","paths":{"/items":{"post":{}}},"definitions":{"Item":{}}}"#,
            "openapi",
            &[ApiPath, ApiOperation, Schema],
        ),
        (
            "schema.gql",
            "type Item { id: ID }\ninterface Named { name: String }\ninput Filter { id: ID }\nenum State { OPEN }\nunion Choice = Item\nscalar Date\nquery Fetch { item { id } }\nmutation Update { update }\nsubscription Events { events }\n",
            "graphql",
            &[GraphqlType, GraphqlOperation],
        ),
        (
            "api.proto",
            "package example.v1;\nmessage Item {}\nenum State { OPEN = 0; }\nservice Inventory { rpc Get (Item) returns (Item); }\n",
            "protobuf",
            &[Package, Message, Enum, Service, Rpc],
        ),
        (
            "migration.sql",
            "CREATE TEMP TABLE items (id INT);\nCREATE OR REPLACE VIEW active AS SELECT id FROM items;\nCREATE MATERIALIZED VIEW snapshot AS SELECT id FROM items;\nCREATE INDEX lookup ON items (id);\n",
            "sql",
            &[Table, View, MaterializedView, Index],
        ),
        (
            "config.toml",
            "[database]\nport = 5432\n",
            "config",
            &[ConfigKey],
        ),
    ];
    for (path, source, extractor, expected) in fixtures {
        let result = extract(path, source.as_bytes(), &KnowledgeLimits::default());
        for kind in *expected {
            assert!(
                result.items.iter().any(|item| item.kind == *kind),
                "{path}: missing {kind:?}"
            );
        }
        for item in result.items {
            assert_eq!(item.extractor, format!("rhumbly.knowledge.{extractor}/1"));
            assert_eq!(
                item.certainty,
                if item.kind == Citation {
                    Certainty::Candidate
                } else {
                    Certainty::Explicit
                }
            );
            let start = usize::try_from(item.byte_range.start()).expect("start");
            let end = usize::try_from(item.byte_range.end()).expect("end");
            assert!(
                source
                    .get(start..end)
                    .is_some_and(|slice| !slice.is_empty()),
                "{path}: {start}..{end}"
            );
        }
    }
}

#[test]
fn configuration_keys_exclude_values_and_sensitive_subtrees() {
    for (path, source) in [
        (
            "settings.toml",
            "[service]\nhost = 'value-marker'\n[service.private_key]\nleaked_child = 'value-marker'\n",
        ),
        (
            "settings.yml",
            "service:\n  host: |\n    value-marker: ignored\n  password:\n    leaked_child: value-marker\n",
        ),
        (
            "settings.json",
            r#"{"service":{"host":"value-marker","api_key":{"leaked_child":"value-marker"}}}"#,
        ),
    ] {
        let result = extract(path, source.as_bytes(), &KnowledgeLimits::default());
        let names: Vec<_> = result
            .items
            .iter()
            .map(|item| item.qualified_name.as_str())
            .collect();
        assert!(names.contains(&"service.host"), "{path}: {names:?}");
        for forbidden in [
            "value-marker",
            "leaked_child",
            "private_key",
            "api_key",
            "password",
        ] {
            assert!(
                names.iter().all(|name| !name.contains(forbidden)),
                "{path}: {names:?}"
            );
        }
    }
}

proptest! {
    #[test]
    fn arbitrary_bytes_respect_ranges_and_limits(
        bytes in prop::collection::vec(any::<u8>(), 0..512),
        unicode in prop::collection::vec(any::<char>(), 0..64),
        max_items in 0usize..8,
        max_citations in 0usize..5,
        max_depth in 0usize..6,
    ) {
        let limits = KnowledgeLimits { max_items, max_citations, max_depth, ..KnowledgeLimits::default() };
        let ascii: Vec<_> = bytes.iter().map(|byte| byte & 0x7f).collect();
        for path in PATHS {
            for source in [
                bytes.clone(),
                ascii.clone(),
                unicode.iter().collect::<String>().into_bytes(),
                [b"# Intro\n## Next\n`Cache::refresh` `foo` `bar`\n".as_slice(), &ascii].concat(),
            ] {
                let result = extract(path, &source, &limits);
                prop_assert!(result.items.len() <= max_items);
                prop_assert!(result.items.iter().filter(|item| item.kind == KnowledgeKind::Citation).count() <= max_citations);
                for item in result.items {
                    prop_assert!(item.byte_range.start() <= item.byte_range.end());
                    prop_assert!(item.byte_range.end() <= source.len() as u64);
                }
            }
        }
    }
}

#[test]
fn markdown_adr_title_is_detected_outside_adr_directories() {
    let result = extract(
        "notes.md",
        b"# ADR-17 Use SQLite\n\n```md\n# False heading\n`false_symbol`\n```\n",
        &KnowledgeLimits::default(),
    );
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].kind, KnowledgeKind::Adr);
    assert_eq!(result.items[0].qualified_name, "ADR-17 Use SQLite");
}

#[test]
fn input_size_deadline_and_depth_limits_are_reported_as_partial() {
    let source = br#"{"one":{"two":{"three":1}}}"#;
    let defaults = KnowledgeLimits::default();
    for limits in [
        KnowledgeLimits {
            max_input_bytes: source.len() - 1,
            ..defaults.clone()
        },
        KnowledgeLimits {
            timeout: std::time::Duration::ZERO,
            ..defaults.clone()
        },
        KnowledgeLimits {
            max_depth: 1,
            ..defaults
        },
    ] {
        let result = extract("config.json", source, &limits);
        assert!(result.partial);
        assert!(
            result
                .items
                .iter()
                .all(|item| !item.qualified_name.contains("three"))
        );
    }
}

#[test]
fn declaration_scanners_ignore_keywords_in_comments_and_strings() {
    for (path, source, expected) in [
        (
            "api.graphql",
            "# type Fake {}\n\"\"\"type Fake {}\"\"\"\nscalar Real",
            "Real",
        ),
        (
            "api.proto",
            "// message Fake {}\noption java_package = \"message Fake {}\";\nmessage Real {}",
            "Real",
        ),
        (
            "schema.sql",
            "-- CREATE TABLE Fake(a int);\nSELECT 'CREATE VIEW Fake AS SELECT 1';\nCREATE TABLE Real(a int);",
            "Real",
        ),
    ] {
        let result = extract(path, source.as_bytes(), &KnowledgeLimits::default());
        let names: Vec<_> = result
            .items
            .iter()
            .map(|item| item.qualified_name.as_str())
            .collect();
        assert_eq!(names, [expected], "{path}");
    }
}

#[test]
fn yaml_redacts_indentless_and_flow_sensitive_subtrees() {
    for source in [
        "credentials:\n- private_label: hidden\npublic_key: acceptable\n",
        "credentials: {private_label: hidden}\npublic_key: acceptable\n",
        "credentials:\n  - {private_label: hidden}\npublic_key: acceptable\n",
    ] {
        let output = extract(
            "config.yaml",
            source.as_bytes(),
            &KnowledgeLimits::default(),
        );
        let names: Vec<_> = output
            .items
            .iter()
            .map(|item| item.qualified_name.as_str())
            .collect();
        assert_eq!(names, ["public_key"]);
    }
}

#[test]
fn flow_yaml_openapi_extracts_operation_and_schema_without_scalar_values() {
    let source = "openapi: 3.0.0\npaths: {/auth: {get: {operationId: scalar-marker}}}\ncomponents: {schemas: {Auth: {type: object}}}\n";
    let output = extract("api.yaml", source.as_bytes(), &KnowledgeLimits::default());
    let names: Vec<_> = output
        .items
        .iter()
        .map(|item| item.qualified_name.as_str())
        .collect();
    assert_eq!(names, ["/auth", "GET /auth", "Auth"]);
}
