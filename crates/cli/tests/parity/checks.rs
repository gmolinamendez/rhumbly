#[path = "facts.rs"]
mod facts;
#[path = "live.rs"]
mod live;
pub(super) use live::{MissingServer, Unsupported};

use facts::{array, grounded_slice, offset, validate};

use super::{
    config::Capability,
    runner::{Fixture, json},
};
use anyhow::{Context, Result, bail, ensure};
use std::process::Output;

pub fn run(row: &Capability, fixture: &Fixture) -> Result<(Output, Result<()>)> {
    let expected = &fixture.expected;
    let mut command = fixture.rhumbly();
    command.args(command_prefix(row)?.split_whitespace());
    let output = match row.id.as_str() {
        "graph.index_repository" => fixture.index.clone(),
        "graph.list_projects" | "graph.delete_project" => {
            if row.id == "graph.delete_project" {
                command.arg("fixture");
            }
            command
                .arg("--registry")
                .arg(fixture.registry()?)
                .output()?
        }
        "graph.compare_graphs" => fixture.compare_generations()?,
        "graph.ingest_traces" => fixture.ingest_trace()?,
        "graph.search_graph" | "ide.search_symbol" | "graph.get_code_snippet" => {
            if row.id == "graph.get_code_snippet" {
                command.arg("--snippet");
            }
            command.arg(&expected.symbol).output()?
        }
        "graph.search_code" | "ide.search_text" => command.arg(&expected.symbol).output()?,
        "ide.search_regex" => command
            .arg(format!(r"\b{}\(", regex_name(&expected.symbol)?))
            .output()?,
        "ide.search_file" => command.arg(&expected.source).output()?,
        "ide.list_directory_tree" => command.arg(".").output()?,
        "ide.search_structural" => command
            .args([&expected.ast_query, "--language", fixture.language])
            .output()?,
        "graph.query_graph" => command
            .args([
                "--match",
                "(a:symbol)-[:calls|implements|extends]->(b:symbol)",
            ])
            .output()?,
        "graph.trace_path" => command
            .args([&expected.caller, &expected.symbol])
            .output()?,
        "graph.get_file_outline" => command.arg(&expected.source).output()?,
        "graph.detect_changes" => fixture.with_modified_source(&mut command)?,
        "ide.git_status" => fixture.with_git_status(&mut command)?,
        "ide.generate_psi_tree" => command.arg(&expected.source).output()?,
        "ide.read_file" => command.arg(&expected.source).output()?,
        "ide.laravel_get_eloquent_model"
        | "ide.laravel_get_blade_component"
        | "ide.laravel_get_view_meta" => {
            let (root, truth, output) = fixture.laravel_application()?;
            let verdict = json(&output)
                .and_then(|report| facts::laravel::validate(row, &root, &truth, &report));
            return Ok((output, verdict));
        }
        "ide.laravel_get_routes" => command
            .args([
                expected
                    .route
                    .as_deref()
                    .context("route fixture needs route")?,
                "--category",
                "route",
            ])
            .output()?,
        "rhumbly.dead_code"
        | "graph.index_status"
        | "graph.get_architecture"
        | "graph.get_graph_schema"
        | "graph.check_index_coverage"
        | "ide.get_project_modules"
        | "ide.get_run_configurations"
        | "ide.get_repositories" => command.output()?,
        "ide.get_project_dependencies" => fixture.project_dependencies()?,
        _ if row.named_need() == Some("lsp") => return live::run(row, fixture, command),
        _ => bail!("no parity probe for {}", row.id),
    };
    let verdict = json(&output).and_then(|report| validate(row, fixture, &report));
    Ok((output, verdict))
}

fn regex_name(symbol: &str) -> Result<&str> {
    ensure!(
        symbol
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'),
        "fixture symbol must be a simple identifier"
    );
    Ok(symbol)
}

// Catalog strings document the probes. Only these fixed commands can execute.
fn command_prefix(row: &Capability) -> Result<&'static str> {
    let command = match row.id.as_str() {
        "graph.index_repository" => "index",
        "graph.index_status" => "status",
        "ide.git_status" => "status --git",
        "graph.list_projects" => "registry list",
        "graph.delete_project" => "registry remove --purge",
        "graph.search_graph" | "graph.get_code_snippet" | "ide.search_symbol" => "symbol",
        "graph.search_code" | "ide.search_text" => "search --mode literal",
        "graph.compare_graphs" => "diff",
        "graph.ingest_traces" => "traces ingest <file>",
        "graph.query_graph" => "query",
        "graph.trace_path" => "path",
        "graph.get_file_outline" => "outline",
        "graph.get_architecture" => "architecture",
        "graph.get_graph_schema" => "graph --mode schema",
        "rhumbly.dead_code" => "graph --mode health",
        "graph.detect_changes" => "impact",
        "graph.check_index_coverage" => "status --coverage",
        "rhumbly.live_definition" => "semantic definition",
        "rhumbly.live_references" => "semantic references",
        "ide.get_symbol_info" => "semantic hover",
        "ide.search_regex" => "search --mode regex",
        "ide.search_file" | "ide.list_directory_tree" => "search --mode path",
        "ide.search_structural" => "search --mode ast",
        "ide.analyze_calls" => "semantic call-hierarchy",
        "ide.get_file_problems" => "diagnostics",
        "ide.get_inspections" | "ide.lint_files" => "diagnostics --workspace",
        "ide.apply_quick_fix" => "semantic quick-fix",
        "ide.optimize_imports" => "semantic organize-imports",
        "ide.reformat_file" => "semantic format",
        "ide.rename_refactoring" => "semantic rename",
        "ide.generate_psi_tree" => "ast",
        "ide.read_file" => "context",
        "ide.get_project_modules" | "ide.get_repositories" => "workspace",
        "ide.get_project_dependencies" => "deps",
        "ide.get_run_configurations" => "targets",
        "ide.laravel_get_routes"
        | "ide.laravel_get_eloquent_model"
        | "ide.laravel_get_blade_component"
        | "ide.laravel_get_view_meta" => "app",
        _ => bail!("no Rhumbly command implemented for {}", row.id),
    };
    ensure!(
        row.rhumbly == command,
        "catalog command for {} must be {command}",
        row.id
    );
    Ok(command)
}
