#[path = "project_model.rs"]
mod project_model;

use crate::{
    config::Capability,
    runner::{Fixture, json},
};
use anyhow::{Result, bail, ensure};
use serde_json::Value;
use std::path::Path;

#[path = "facts/graph.rs"]
mod graph;
#[path = "facts/laravel.rs"]
pub(super) mod laravel;
use graph::{graph_call, graph_dispatch};
#[path = "facts/ast.rs"]
mod ast;
use ast::ast_fixture_function;

pub(super) fn validate(row: &Capability, fixture: &Fixture, report: &Value) -> Result<()> {
    let expected = &fixture.expected;
    let results = array(report, "results");
    let definition = |hit: &Value| {
        hit["path"] == expected.source
            && hit["name"] == expected.symbol
            && hit["line"] == expected.definition_line
    };
    let source_at_line = |line| {
        results
            .iter()
            .any(|hit| hit["path"] == expected.source && hit["line"] == line)
    };
    let (matches, reason) = match row.id.as_str() {
        "ide.generate_psi_tree" => (
            report["schema"] == "rhumbly.ast.v1" && ast_fixture_function(report, fixture),
            "expected a fixture function declaration with its grounded name field",
        ),
        "graph.index_repository" => (
            positive(&report["generation"])
                && report["files_indexed"].as_u64().is_some_and(|n| n >= 3),
            "expected a published generation covering source and manifest",
        ),
        "graph.index_status" => (
            report["generation"] == json(&fixture.index)?["generation"]
                && report["freshness"] == "fresh",
            "expected the published generation to be fresh",
        ),
        "graph.list_projects" => (
            array(report, "repos").iter().any(|repo| {
                repo["id"] == "fixture"
                    && repo["root"].as_str().is_some_and(|root| {
                        Path::new(root) == rhumbly_core::simplified(&fixture.root)
                    })
            }),
            "expected the registered fixture project",
        ),
        "graph.delete_project" => (
            report["removed"]["id"] == "fixture" && index_removed(fixture)?,
            "registration was removed but the project index remains",
        ),
        "graph.compare_graphs" => (
            report["status"] == "available"
                && report["from_generation"] != report["to_generation"]
                && (!array(&report["symbols"], "added").is_empty()
                    || !array(&report["symbols"], "removed").is_empty()
                    || !array(&report["symbols"], "changed").is_empty()),
            "expected symbol changes between retained generations",
        ),
        "rhumbly.dead_code" => (
            array(report, "dead_code").iter().any(|hit| {
                hit["name"] == "parity_uncalled"
                    && hit["path"] == expected.source
                    && hit["certainty"] == "candidate"
                    && grounded_slice(&fixture.source, &hit["byte_range"]).is_some_and(|text| {
                        text.starts_with("fn parity_uncalled(")
                            || text.starts_with("func parity_uncalled(")
                    })
            }),
            "expected the labeled private function as a source-grounded candidate",
        ),
        "graph.search_graph" | "ide.search_symbol" => (
            results.iter().any(definition),
            "expected a definition at the labeled source line",
        ),
        "graph.get_file_outline" => (
            results.iter().any(definition)
                && results
                    .iter()
                    .any(|hit| hit["name"] == expected.caller && hit["path"] == expected.source),
            "expected both labeled definitions in the outline",
        ),
        "graph.get_code_snippet" => (
            results.iter().filter(|hit| definition(hit)).any(|hit| {
                grounded_slice(&fixture.source, &hit["byte_range"])
                    .is_some_and(|text| hit["snippet"]["text"] == text)
            }),
            "expected the exact source slice of the labeled definition",
        ),
        "graph.search_code" | "ide.search_text" | "ide.search_regex" => (
            source_at_line(expected.definition_line) && source_at_line(expected.call_line),
            "expected matches at the definition and call",
        ),
        "ide.search_file" => (
            results
                .iter()
                .any(|hit| hit["kind"] == "path" && hit["path"] == expected.source),
            "expected a path hit for the source file",
        ),
        "ide.search_structural" => (
            results.iter().any(|hit| {
                hit["path"] == expected.source
                    && hit["line"] == expected.definition_line
                    && grounded_slice(&fixture.source, &hit["byte_range"]) == Some(&expected.symbol)
            }),
            "expected an AST capture of the labeled definition name",
        ),
        "graph.query_graph" => {
            let direct = graph_call(
                report,
                fixture,
                &expected.caller,
                &expected.symbol,
                expected.call_line,
            );
            let dispatch = match (
                expected.dispatch_implementation.as_deref(),
                expected.dispatch_base.as_deref(),
            ) {
                (Some(implementation), Some(base)) => {
                    graph_dispatch(report, fixture, implementation, base)
                }
                _ => {
                    return Err(super::Unsupported(
                        "fixture has no explicit base-type evidence for conservative dispatch"
                            .into(),
                    )
                    .into());
                }
            };
            (
                direct && dispatch,
                if !direct {
                    "missing a verified direct graph edge"
                } else {
                    "missing candidate or inferred implements/extends evidence"
                },
            )
        }
        "graph.trace_path" => (
            results.iter().any(|hit| {
                hit["start"]["name"] == expected.caller
                    && array(hit, "steps").len() == 1
                    && hit["steps"][0]["target"]["name"] == expected.symbol
                    && hit["steps"][0]["site"]["path"] == expected.source
                    && hit["steps"][0]["site"]["line"] == expected.call_line
            }),
            "expected a one-step path at the labeled direct call",
        ),
        "graph.get_architecture" => (
            array(report, "modules").iter().any(|module| {
                module["path"] == source_module(&expected.source) && positive(&module["files"])
            }),
            "expected an architecture module containing the fixture source",
        ),
        "graph.get_graph_schema" => (
            array(report, "labels")
                .iter()
                .any(|label| label == "symbol")
                && ["calls", "defines", "implements"].iter().all(|kind| {
                    array(report, "relationship_types")
                        .iter()
                        .any(|value| value == *kind)
                }),
            "expected symbol and call, definition and implementation schema entries",
        ),
        "graph.detect_changes" => (
            array(report, "changed_files")
                .iter()
                .any(|change| change["path"] == expected.source)
                && array(report, "changed_symbols").iter().any(|change| {
                    change["path"] == expected.source
                        && change["qualified_name"]
                            .as_str()
                            .is_some_and(|name| name.ends_with(&expected.symbol))
                }),
            "expected the modified file and changed definition",
        ),
        "graph.check_index_coverage" => (
            array(&report["coverage"], "languages")
                .iter()
                .any(|coverage| {
                    coverage["language"] == fixture.language
                        && positive(&coverage["indexed_files"])
                        && coverage["indexed_files"] == coverage["extracted_files"]
                        && coverage["error_files"] == 0
                })
                && array(&report["coverage"], "manifests")
                    .iter()
                    .any(|value| value == &expected.manifest),
            "expected extraction and manifest coverage",
        ),
        "ide.read_file" => (
            array(report, "items")
                .iter()
                .any(|item| item["path"] == expected.source && item["text"] == fixture.source),
            "expected the complete source file in one result",
        ),
        "ide.list_directory_tree" => {
            let source = tree_contains(report, &expected.source);
            let diagnostic = tree_contains(report, &expected.diagnostic_file);
            let manifest = tree_contains(report, &expected.manifest);
            (
                source && diagnostic && manifest,
                "expected a directory tree containing the fixture source, diagnostic and manifest",
            )
        }
        "ide.get_project_modules" => (
            project_model::modules(fixture, report),
            "expected the project manifest and SDK declaration in workspace topology",
        ),
        "ide.get_project_dependencies" => (
            project_model::dependencies(fixture, report),
            "expected project identity, declared constraint and matching lockfile version",
        ),
        "ide.get_run_configurations" => (
            project_model::targets(fixture, report),
            "expected a source-grounded target from the project declaration",
        ),
        "ide.get_repositories" => (
            report["git"]["kind"] == "main"
                && report["git"]["revision"] == json(&fixture.index)?["revision"],
            "expected the fixture Git repository and revision",
        ),
        "ide.git_status" => (
            report["modified"] == 1
                && array(report, "modified_paths")
                    .iter()
                    .any(|path| path == &expected.source)
                && array(report, "staged")
                    .iter()
                    .any(|path| path == &expected.source)
                && array(report, "unstaged")
                    .iter()
                    .any(|path| path == &expected.source),
            "expected Git working-tree status including staged changes",
        ),
        "graph.ingest_traces" => (
            report["evidence_kind"] == "observed_runtime"
                && array(report, "observations").iter().any(|observation| {
                    observation["file_path"] == expected.source
                        && observation["source_id"].is_string()
                        && matches!(
                            observation["certainty"].as_str(),
                            Some("inferred" | "candidate")
                        )
                }),
            "expected a separately stored runtime observation mapped to the fixture symbol",
        ),
        "ide.laravel_get_routes" => (
            array(report, "facts").iter().any(|fact| {
                fact["category"] == "route"
                    && fact["path"].as_str() == expected.route_file.as_deref()
                    && fact["name"].as_str() == expected.route.as_deref()
            }),
            "expected the labeled Laravel route at its declaration file",
        ),
        _ => bail!("no parity validator for {}", row.id),
    };
    ensure!(matches, "{reason}");
    Ok(())
}

fn index_removed(fixture: &Fixture) -> Result<bool> {
    let report = json(&fixture.rhumbly().arg("status").output()?)?;
    Ok(report["generation"].is_null() && report["freshness"] == "unavailable")
}

fn tree_contains(report: &Value, path: &str) -> bool {
    array(report, "results")
        .iter()
        .any(|hit| hit["kind"] == "path" && hit["path"] == path)
        || report["path"] == path
        || array(report, "children")
            .iter()
            .any(|child| tree_contains(child, path))
}

fn source_module(path: &str) -> &str {
    path.rsplit_once('/').map_or(".", |(parent, _)| parent)
}

pub(super) fn grounded_slice<'a>(source: &'a str, range: &Value) -> Option<&'a str> {
    source.get(offset(range, "start")?..offset(range, "end")?)
}

pub(super) fn offset(range: &Value, name: &str) -> Option<usize> {
    usize::try_from(range[name].as_u64()?).ok()
}

fn positive(value: &Value) -> bool {
    value.as_u64().is_some_and(|n| n > 0)
}

pub(super) fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}
