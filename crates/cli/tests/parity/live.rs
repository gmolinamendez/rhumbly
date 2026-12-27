#[path = "live_health.rs"]
mod health;

use super::{array, grounded_slice, offset};
use crate::{
    config::Capability,
    report::policy::uses_alternative_php_server,
    runner::{Fixture, json},
};
use anyhow::{Context, Result, bail, ensure};
use assert_cmd::Command;
use serde_json::Value;
use std::{fs, process::Output};

#[derive(Debug)]
pub(crate) struct Unsupported(pub(crate) String);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Unsupported {}

/// The default server lacks the operation and the server that has it is not installed.
#[derive(Debug)]
pub(crate) struct MissingServer(String);

impl std::fmt::Display for MissingServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for MissingServer {}

#[derive(Debug)]
struct Rejected;

impl std::fmt::Display for Rejected {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("server declined the rename")
    }
}

impl std::error::Error for Rejected {}

const ALTERNATIVE_PHP_SERVER: &str = "phpactor";
const NEW_NAME: &str = "parity_renamed";

pub(super) fn run(
    row: &Capability,
    fixture: &Fixture,
    command: Command,
) -> Result<(Output, Result<()>)> {
    if matches!(
        row.id.as_str(),
        "ide.get_inspections" | "ide.lint_files" | "ide.reformat_file"
    ) {
        return health::run(row, fixture, command);
    }
    let expected = &fixture.expected;
    // The quick fix targets the unused import: the deliberate type error (a string
    // assigned to an integer) has no fix in rust-analyzer, gopls or tsserver.
    let diagnostic = row.id == "ide.get_file_problems";
    let path = if diagnostic {
        &expected.diagnostic_file
    } else {
        &expected.source
    };
    let source = fs::read_to_string(fixture.root.join(path))?;
    let mut arguments: Vec<String> = Vec::new();
    let mut push = |values: &[&str]| arguments.extend(values.iter().map(|&value| value.into()));
    push(&["--trust-lsp", "--timeout", "30", "--path", path]);
    match row.id.as_str() {
        "rhumbly.live_definition"
        | "rhumbly.live_references"
        | "ide.get_symbol_info"
        | "ide.rename_refactoring" => {
            push(&[
                "--line",
                &expected.call_line.to_string(),
                "--col",
                &expected.call_column.to_string(),
            ]);
            if row.id == "ide.rename_refactoring" {
                push(&["--new-name", NEW_NAME]);
            } else if row.id == "rhumbly.live_references" {
                push(&["--include-declaration"]);
            }
        }
        "ide.analyze_calls" => {
            push(&["--symbol", &expected.caller, "--direction", "outgoing"]);
        }
        "ide.apply_quick_fix" => {
            let line =
                line_of(&source, &expected.unused_import).context("missing unused import")?;
            let (start, end) = line_bounds(&source, line).context("missing unused import line")?;
            push(&[
                "--byte-offset",
                &start.to_string(),
                "--end-offset",
                &end.to_string(),
            ]);
        }
        "ide.get_file_problems" | "ide.optimize_imports" => {}
        _ => bail!("no live parity probe for {}", row.id),
    }
    let first = probe(row, fixture, command, &arguments, path, &source)?;
    let unsupported = matches!(&first.1, Err(error) if error.is::<Unsupported>());
    if unsupported && fixture.language == "php" && uses_alternative_php_server(&row.id) {
        if let Some(reason) = fixture.missing_tool(ALTERNATIVE_PHP_SERVER)? {
            return Ok((first.0, Err(MissingServer(reason).into())));
        }
        let mut command = fixture.rhumbly();
        command
            .args(row.rhumbly.split_whitespace())
            .args(["--server", ALTERNATIVE_PHP_SERVER]);
        let second = probe(row, fixture, command, &arguments, path, &source)?;
        return Ok((second.0, second.1.map_err(rejected_as_unsupported)));
    }
    Ok(first)
}

/// Phpactor covers operations missing from Intelephense's free tier. A request it
/// declines is still an unsupported capability, not a wrong answer.
fn rejected_as_unsupported(error: anyhow::Error) -> anyhow::Error {
    if error.is::<Rejected>() || error.is::<Unsupported>() {
        return Unsupported(format!(
            "intelephense: unsupported_method; {ALTERNATIVE_PHP_SERVER}: {error}"
        ))
        .into();
    }
    error
}

fn probe(
    row: &Capability,
    fixture: &Fixture,
    mut command: Command,
    arguments: &[String],
    path: &str,
    source: &str,
) -> Result<(Output, Result<()>)> {
    let output = command.args(arguments).output()?;
    let verdict = json(&output).and_then(|report| match report["reason"].as_str() {
        Some("unsupported_method") => {
            Err(Unsupported("server reports unsupported_method".into()).into())
        }
        _ if report["rejected"] == true => Err(Rejected.into()),
        Some(reason) => bail!("language server result: {reason}"),
        None => {
            ensure!(
                fs::read_to_string(fixture.root.join(path))? == source,
                "Rhumbly changed the source"
            );
            validate(row, fixture, &report, source)
        }
    });
    Ok((output, verdict))
}

fn validate(row: &Capability, fixture: &Fixture, report: &Value, source: &str) -> Result<()> {
    let expected = &fixture.expected;
    let (matches, reason) = match row.id.as_str() {
        "rhumbly.live_definition" | "rhumbly.live_references" => {
            let line = if row.id == "rhumbly.live_definition" {
                expected.definition_line
            } else {
                expected.call_line
            };
            (
                array(report, "locations").iter().any(|location| {
                    location["path"] == expected.source
                        && location["line"] == line
                        && grounded_slice(source, &location["byte_range"]) == Some(&expected.symbol)
                }),
                "expected a grounded location for the labeled symbol",
            )
        }
        "ide.get_symbol_info" => (
            report["hover"]["path"] == expected.source
                && report["hover"]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains(&expected.symbol)),
            "expected grounded hover text naming the direct callee",
        ),
        "ide.analyze_calls" => (
            [&expected.symbol, &expected.dispatch_symbol]
                .into_iter()
                .zip([expected.call_line, expected.dispatch_line])
                .all(|(name, line)| {
                    array(report, "outgoing").iter().any(|edge| {
                        display_name_matches(&edge["item"]["name"], name)
                            && array(edge, "call_sites")
                                .iter()
                                .any(|site| site["path"] == expected.source && site["line"] == line)
                    })
                }),
            if fixture.language == "javascript" {
                "expected the direct call and worker.run(); raw TypeScript language server response omitted worker.run()"
            } else {
                "expected both outgoing calls at the labeled call sites"
            },
        ),
        "ide.get_file_problems" => (
            array(report, "diagnostics").iter().any(|diagnostic| {
                diagnostic["path"] == expected.diagnostic_file
                    && diagnostic["severity"] == "error"
                    && diagnostic["line"] == expected.diagnostic_line
            }),
            "expected an error on the deliberate type-error line",
        ),
        // Servers may send minimal edits (csharp-ls replaces only the differing
        // suffix), so the preview is applied and the result is checked.
        "ide.rename_refactoring" => (
            health::apply_preview(&report["preview"], &expected.source, source).is_some_and(
                |renamed| {
                    [expected.definition_line, expected.call_line]
                        .into_iter()
                        .all(|line| {
                            renamed.lines().nth(line - 1).is_some_and(|text| {
                                text.contains(NEW_NAME) && !has_word(text, &expected.symbol)
                            })
                        })
                },
            ),
            "expected grounded rename edits for the definition and direct call",
        ),
        "ide.apply_quick_fix" => (
            line_of(source, &expected.unused_import).is_some_and(|line| {
                actions_edit(report, "quickfix", |edit| {
                    edit["path"] == expected.source && overlaps_line(edit, source, line)
                })
            }),
            "expected a quick-fix preview editing the unused import line",
        ),
        "ide.optimize_imports" => (
            array(report, "actions").iter().any(|action| {
                (matches_kind(action, "source.organizeImports")
                    || matches_kind(action, "source.removeUnusedImports"))
                    && health::apply_preview(&action["preview"], &expected.source, source)
                        .is_some_and(|updated| !updated.contains(&expected.unused_import))
            }),
            "expected an organize-imports preview removing the unused import",
        ),
        _ => bail!("no live parity validator for {}", row.id),
    };
    ensure!(matches, "{reason}");
    Ok(())
}

fn actions_edit(report: &Value, kind: &str, check: impl Fn(&Value) -> bool) -> bool {
    array(report, "actions").iter().any(|action| {
        matches_kind(action, kind) && array(&action["preview"], "edits").iter().any(&check)
    })
}

fn matches_kind(action: &Value, kind: &str) -> bool {
    let labeled = if action["source"].is_null() {
        action["synthesized_from_diagnostic"].is_null()
    } else {
        action["source"] == "rhumbly"
            && (action["synthesized_from_diagnostic"].is_string()
                || action["synthesized_from_diagnostic"].is_number())
            && action["preview"]["certainty"] == "inferred"
    };
    labeled
        && action["kind"].as_str().is_some_and(|actual| {
            actual == kind
                || actual
                    .strip_prefix(kind)
                    .is_some_and(|suffix| suffix.starts_with('.'))
        })
}

fn overlaps_line(edit: &Value, source: &str, line: usize) -> bool {
    let Some((start, end)) = line_bounds(source, line) else {
        return false;
    };
    let range = &edit["byte_range"];
    offset(range, "start").is_some_and(|position| position < end)
        && offset(range, "end").is_some_and(|position| position >= start)
}

/// Whether `word` appears in `text` as a whole identifier.
fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(index, _)| {
        let identifier = |ch: char| ch.is_alphanumeric() || ch == '_';
        !text[..index].chars().next_back().is_some_and(identifier)
            && !text[index + word.len()..]
                .chars()
                .next()
                .is_some_and(identifier)
    })
}

/// Hierarchy item names compared without a trailing parameter list: csharp-ls
/// displays methods as `name(Type)`, other servers as `name`.
fn display_name_matches(value: &Value, expected: &str) -> bool {
    value.as_str().is_some_and(|name| {
        name == expected || (name.ends_with(')') && name.split('(').next() == Some(expected))
    })
}

/// 1-based line of the first occurrence of `needle`.
fn line_of(source: &str, needle: &str) -> Option<usize> {
    let index = source.find(needle)?;
    Some(source[..index].matches('\n').count() + 1)
}

fn line_bounds(source: &str, line: usize) -> Option<(usize, usize)> {
    let mut start = 0;
    for (index, text) in source.split_inclusive('\n').enumerate() {
        if index + 1 == line {
            return Some((start, start + text.trim_end_matches('\n').len()));
        }
        start += text.len();
    }
    None
}
