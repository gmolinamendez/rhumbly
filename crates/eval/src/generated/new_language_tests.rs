#![allow(clippy::expect_used)]

use crate::{
    Kind,
    scip::tests::{bytes_field, document, occurrence},
};
use std::fs;

use super::{Repository, derive};

struct Fixture {
    language: &'static str,
    tool: &'static str,
    version: &'static str,
    suffix: &'static str,
    symbol: &'static str,
    source: &'static str,
    name: &'static str,
    encoding: u32,
}

#[test]
fn node_indexer_ranges_map_utf16_columns_to_source_bytes() {
    for (language, suffix, symbol) in [
        (
            "typescript",
            "ts",
            "scip-typescript npm . . `demo.ts`/Box#run().",
        ),
        (
            "javascript",
            "js",
            "scip-typescript npm . . `demo.js`/Box#run().",
        ),
    ] {
        check_fixture(Fixture {
            language,
            tool: "scip-typescript",
            version: "0.6.2",
            suffix,
            symbol,
            source: "class Box { /* 😀 */ run() {} }\n/* 😀 */ new Box().run();\n",
            name: "run",
            encoding: 2,
        });
    }
}

#[test]
fn python_indexer_ranges_map_implicit_encoding_to_source_bytes() {
    check_fixture(Fixture {
        language: "python",
        tool: "scip-python",
        version: "0.6.8",
        suffix: "py",
        symbol: "scip-python python demo 1 demo/Box#run().",
        source: "class Box:\n    def run(self): pass\n'😀'; Box().run()\n",
        name: "run",
        encoding: 0,
    });
}

#[test]
fn go_indexer_typed_ranges_label_definitions_and_call_sites() {
    check_fixture(Fixture {
        language: "go",
        tool: "scip-go",
        version: "0.2.10",
        suffix: "go",
        symbol: "scip-go gomod github.com/example/demo test `github.com/example/demo`/Box#Run().",
        source: "package demo\ntype Box struct{}\nfunc (Box) Run() {}\nfunc Call() { /* 😀 */ Box{}.Run() }\n",
        name: "Run",
        encoding: 1,
    });
}

fn check_fixture(fixture: Fixture) {
    let directory = tempfile::tempdir().expect("create checkout");
    let checkout = directory.path().canonicalize().expect("canonical checkout");
    let path = format!("demo.{}", fixture.suffix);
    fs::write(checkout.join(&path), fixture.source).expect("write source");
    let repo = repository(fixture.language);
    let input = index(&fixture, &path);
    let (queries, metadata) = derive(
        &repo,
        &checkout,
        &input,
        fixture.tool,
        fixture.version,
        42,
        25,
    )
    .expect("derive SCIP truth");

    assert_eq!(queries.len(), 2, "{}", fixture.language);
    for (kind, (start, name)) in [Kind::Definition, Kind::CallSites]
        .into_iter()
        .zip(fixture.source.match_indices(fixture.name))
    {
        let query = queries
            .iter()
            .find(|query| query.kind == kind)
            .expect("query kind");
        assert_eq!(query.target(), format!("Box.{}", fixture.name));
        assert_eq!(query.relevant.len(), 1);
        let label = &query.relevant[0];
        assert_eq!(
            (&label.path, label.start_byte, label.end_byte),
            (&path, Some(start), Some(start + name.len()))
        );
    }
    let metadata = serde_json::to_value(metadata).expect("serialize metadata");
    assert_eq!(metadata["tool"], fixture.tool);
    assert_eq!(metadata["tool_version"], fixture.version);
    assert_eq!(
        metadata["scip_blake3"],
        blake3::hash(&input).to_hex().as_str()
    );
}

fn index(fixture: &Fixture, path: &str) -> Vec<u8> {
    let mut occurrences = Vec::new();
    for (line, text) in fixture.source.lines().enumerate() {
        let Some(start) = text.find(fixture.name) else {
            continue;
        };
        let column = if fixture.encoding == 1 {
            start
        } else {
            text[..start].encode_utf16().count()
        };
        let range = [line, column, column + fixture.name.len()]
            .map(|value| u32::try_from(value).expect("small fixture"));
        let role = if occurrences.is_empty() {
            1
        } else if fixture.tool == "scip-typescript" {
            0
        } else {
            8
        };
        let mut record = occurrence(
            if fixture.tool == "scip-go" {
                &[]
            } else {
                &range
            },
            fixture.symbol,
            role,
            false,
        );
        if fixture.tool == "scip-go" {
            let [line, start, end] =
                range.map(|value| u8::try_from(value).expect("single-byte varint"));
            bytes_field(8, &[8, line, 16, start, 24, end], &mut record);
        }
        occurrences.push(record);
    }
    let mut index = Vec::new();
    bytes_field(
        2,
        &document(path, fixture.encoding, &occurrences),
        &mut index,
    );
    index
}

pub(super) fn repository(language: &str) -> Repository {
    toml::from_str(&format!(
        r#"
id = "demo"
url = "https://github.com/example/demo"
sha = "0123456789012345678901234567890123456789"
language = "{}"
loc_band = "10k"
license = "MIT"
"#,
        language
    ))
    .expect("parse fixture repository")
}
