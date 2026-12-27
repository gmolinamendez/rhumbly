#[path = "policy.rs"]
pub(crate) mod policy;

use super::{
    checks,
    config::{Baseline, Capability, Inventory, LANGUAGES, Status},
    runner::Fixture,
    scip_checks,
    scip_setup::ScipFixture,
};
use anyhow::{Result, ensure};
use policy::{indexer_could_not_launch, missing_tool_is_required, retry_lsp_failure};
use rhumbly_context::{Tokenizer, count_code_tokens};
use std::{
    collections::BTreeMap,
    env,
    fmt::{self, Write as _},
    process::Output,
};

pub struct Cell {
    status: Option<Status>,
    size: Option<(usize, usize)>,
    detail: Option<String>,
    missing_required_lsp: bool,
}

impl Cell {
    pub fn measure<'a>(
        row: &'a Capability,
        fixture: &Fixture,
        scip: &mut BTreeMap<&'a str, ScipFixture>,
    ) -> Result<Self> {
        if !row.applies(fixture.language) {
            return Ok(Self {
                status: None,
                size: None,
                detail: None,
                missing_required_lsp: false,
            });
        }
        // Unimplemented mappings remain visible even on hosts missing optional tools.
        if row.rhumbly.is_empty() {
            return Ok(Self::unmeasured(
                Status::Missing,
                "no Rhumbly command mapped",
            ));
        }
        if let Some(indexer) = row.scip_indexer(fixture.language) {
            let setup = scip
                .entry(indexer)
                .or_insert_with(|| ScipFixture::new(fixture, indexer));
            return Ok(match setup {
                ScipFixture::Ready(fixture) => {
                    Self::from_probe_result(row, fixture, scip_checks::run(row, fixture))
                }
                ScipFixture::Missing(reason) => Self::unmeasured(Status::Skip, reason.clone()),
                ScipFixture::Failed(reason)
                    if indexer_could_not_launch(reason)
                        && env::var("RHUMBLY_PARITY_REQUIRE_SCIP").as_deref() != Ok("1") =>
                {
                    Self::unmeasured(
                        Status::Skip,
                        format!("indexer could not launch on this host: {reason}"),
                    )
                }
                ScipFixture::Failed(reason) => Self::unmeasured(Status::Fail, reason.clone()),
            });
        }
        if let Some(needs) = row.named_need()
            && let Some(reason) = fixture.missing_tool(needs)?
        {
            return Ok(Self::missing_tool(needs, reason));
        }
        let result = retry_lsp_failure(
            row.named_need(),
            || run_probe(row, fixture),
            |result| match result {
                Ok((_, Ok(()))) => false,
                Ok((_, Err(error)))
                    if error.is::<checks::Unsupported>() || error.is::<checks::MissingServer>() =>
                {
                    false
                }
                _ => true,
            },
        );
        if let Ok((_, Err(error))) = &result
            && error.is::<checks::MissingServer>()
        {
            return Ok(Self::missing_tool("lsp", error.to_string()));
        }
        Ok(Self::from_probe_result(row, fixture, result))
    }

    fn missing_tool(needs: &str, reason: String) -> Self {
        let required = missing_tool_is_required(
            needs,
            env::var("RHUMBLY_PARITY_REQUIRE_LSP").as_deref() == Ok("1"),
        );
        let mut cell = Self::unmeasured(if required { Status::Fail } else { Status::Skip }, reason);
        cell.missing_required_lsp = required;
        cell
    }

    fn from_probe_result(
        row: &Capability,
        fixture: &Fixture,
        result: Result<(Output, Result<()>)>,
    ) -> Self {
        let (output, verdict) = match result {
            Ok(result) => result,
            Err(error) => {
                let detail = format!("{error:#}").chars().take(400).collect::<String>();
                eprintln!("{} / {}: {detail:?}", row.id, fixture.language);
                return Self::unmeasured(Status::Fail, "could not complete the probe");
            }
        };
        let bytes = output.stdout.len();
        let size = Some((bytes, count_code_tokens(&output.stdout)));
        let (status, detail) = match verdict {
            Ok(())
                if row
                    .reference_bytes
                    .get(fixture.language)
                    .is_some_and(|reference| bytes > *reference) =>
            {
                (Status::PassHeavy, None)
            }
            Ok(()) => (Status::Pass, None),
            Err(error) if error.is::<checks::Unsupported>() => {
                (Status::Unsupported, Some(error.to_string()))
            }
            Err(error) => {
                if !output.stderr.is_empty() && !output.status.success() {
                    let detail = String::from_utf8_lossy(&output.stderr);
                    let detail = detail.trim().chars().take(400).collect::<String>();
                    eprintln!("{} / {}: {detail:?}", row.id, fixture.language);
                }
                (Status::Fail, Some(error.to_string()))
            }
        };
        Self {
            status: Some(status),
            size,
            detail,
            missing_required_lsp: false,
        }
    }

    fn unmeasured(status: Status, detail: impl Into<String>) -> Self {
        Self {
            status: Some(status),
            size: None,
            detail: Some(detail.into()),
            missing_required_lsp: false,
        }
    }
}

fn run_probe(row: &Capability, fixture: &Fixture) -> Result<(Output, Result<()>)> {
    if row.named_need().is_some()
        || matches!(
            row.id.as_str(),
            "graph.compare_graphs"
                | "graph.delete_project"
                | "graph.detect_changes"
                | "ide.git_status"
        )
    {
        return checks::run(row, &fixture.isolated()?);
    }
    checks::run(row, fixture)
}

impl fmt::Display for Status {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(match self {
            Self::Pass => "pass",
            Self::PassHeavy => "pass-heavy",
            Self::Unsupported => "unsupported",
            Self::Fail => "fail",
            Self::Missing => "missing",
            Self::Skip => "skip",
        })
    }
}

pub fn render(inventory: &Inventory, matrix: &[Vec<Cell>]) -> String {
    let mut output = format!(
        "# Rhumbly parity matrix\n\nFixture development signals generated by `cargo test -p rhumbly-cli --test parity`.\n\nCells show status and Rhumbly JSON stdout bytes / `{}` tokens when measured.\nA dash marks an excluded row or language.\nPHP `analyze_calls`, `rename_refactoring`, `apply_quick_fix` and `optimize_imports` run on Phpactor when Intelephense reports them unsupported.\n\n| Capability | {} |\n|---|---|---|---|---|---|---|---|\n",
        Tokenizer::RhumblyCodeV1.as_str(),
        LANGUAGES.join(" | ")
    );
    let mut counts = BTreeMap::from([
        (Status::Pass, 0),
        (Status::PassHeavy, 0),
        (Status::Unsupported, 0),
        (Status::Fail, 0),
        (Status::Missing, 0),
        (Status::Skip, 0),
    ]);
    let mut details = BTreeMap::<(_, _), Vec<_>>::new();
    for (row, cells) in inventory.capabilities.iter().zip(matrix) {
        let _ = write!(output, "| `{}` |", row.id);
        for (cell, language) in cells.iter().zip(LANGUAGES) {
            let Some(status) = cell.status else {
                output.push_str(" — |");
                continue;
            };
            *counts.entry(status).or_default() += 1;
            let _ = write!(output, " {status}");
            if let Some((bytes, tokens)) = cell.size {
                let _ = write!(output, " {bytes} / {tokens}");
            }
            output.push_str(" |");
            if let Some(detail) = &cell.detail {
                details.entry((&row.id, detail)).or_default().push(language);
            }
        }
        output.push('\n');
    }
    output.push_str("\n## Status counts\n\n");
    for (status, count) in counts {
        let _ = writeln!(output, "- {status} {count}");
    }
    output.push_str("\n## Open cells\n\n");
    for ((id, detail), languages) in details {
        let _ = writeln!(output, "- `{id}` ({}) — {detail}.", languages.join(", "));
    }
    output.push_str("\n## Excluded capabilities\n\n");
    for row in &inventory.capabilities {
        if let Some(reason) = &row.reason {
            let _ = writeln!(output, "- `{}` — {reason}", row.id);
        }
    }
    output
}

pub fn check_regressions(
    inventory: &Inventory,
    baseline: &Baseline,
    matrix: &[Vec<Cell>],
) -> Result<()> {
    let mut regressions = Vec::new();
    for (row, cells) in inventory.capabilities.iter().zip(matrix) {
        let Some(before) = baseline.status.get(&row.id) else {
            continue;
        };
        for (language, cell) in LANGUAGES.into_iter().zip(cells) {
            if cell.missing_required_lsp {
                let reason = cell
                    .detail
                    .as_deref()
                    .unwrap_or("language server unavailable");
                regressions.push(format!("{} / {language}: {reason}", row.id));
            } else if before.get(language) == Some(&Status::Pass)
                && let Some(
                    status @ (Status::Fail
                    | Status::Missing
                    | Status::PassHeavy
                    | Status::Unsupported),
                ) = cell.status
            {
                regressions.push(format!("{} / {language}: pass → {status}", row.id));
            }
        }
    }
    ensure!(
        regressions.is_empty(),
        "parity regressions:\n{}",
        regressions.join("\n")
    );
    Ok(())
}
