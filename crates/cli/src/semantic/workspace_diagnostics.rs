//! Bounded, file-scoped diagnostic sweep for both push and pull servers.

use super::{DiagnosticsArgs, render_value, verify_source_unchanged};
use crate::{Output, output::OutputFormat, symbol::LanguageArg};
use anyhow::{Context, ensure};
use rhumbly_adapters::lsp_live::{
    LspDiagnosticsResult, LspLiveError, LspReason, read_workspace_file,
};
use rhumbly_core::{Language, RelativePath, Revision};
use rhumbly_workspace::{WalkLimits, Workspace};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

const DEFAULT_BUDGET: usize = 65_536;
const MAX_FILES_PER_LANGUAGE: usize = 64;
const SWEEP_TIME: Duration = Duration::from_secs(30);
const LANGUAGES: [LanguageArg; 7] = [
    LanguageArg::CSharp,
    LanguageArg::Go,
    LanguageArg::JavaScript,
    LanguageArg::Php,
    LanguageArg::Python,
    LanguageArg::Rust,
    LanguageArg::TypeScript,
];

#[derive(Serialize)]
struct Sweep<'a> {
    #[serde(skip)]
    format: OutputFormat,
    #[serde(skip)]
    remaining_file_bytes: usize,
    revision: Option<&'a Revision>,
    files: BTreeMap<RelativePath, LspDiagnosticsResult>,
    coverage: BTreeMap<&'static str, Coverage>,
    truncated: bool,
}

#[derive(Default, Serialize)]
struct Coverage {
    eligible: usize,
    checked: usize,
    unavailable: usize,
    reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

pub(super) fn run(
    mut args: DiagnosticsArgs,
    repo: &Path,
    output: &mut Output<impl Write>,
) -> anyhow::Result<()> {
    let selected = args.live.language.map(Language::from);
    ensure!(
        args.live.server.is_none() || selected.is_some(),
        "--server requires --language for a workspace sweep"
    );
    let budget = args.budget.unwrap_or(DEFAULT_BUDGET);
    let workspace = rhumbly_workspace::discover(repo)?;
    let walked = rhumbly_workspace::walk(&workspace, &WalkLimits::default())?;
    let mut report = Sweep {
        format: output.format(),
        remaining_file_bytes: budget,
        revision: workspace.revision.as_ref(),
        files: BTreeMap::new(),
        coverage: BTreeMap::new(),
        truncated: walked.skipped.unreadable > 0 || walked.skipped.too_deep > 0,
    };
    let deadline = Instant::now() + SWEEP_TIME;
    let mut remaining = args.live.limit;
    for language in LANGUAGES {
        let kind = Language::from(language);
        if selected.is_some_and(|selected| selected != kind) {
            continue;
        }
        let files: Vec<_> = walked
            .files
            .iter()
            .filter(|file| Language::for_path(&file.path) == Some(kind))
            .map(|file| &file.path)
            .collect();
        if files.is_empty() {
            continue;
        }
        args.live.language = Some(language);
        let coverage = sweep_language(
            &args,
            &workspace,
            &files,
            &mut report,
            &mut remaining,
            deadline,
        )?;
        report.truncated |= coverage.checked + coverage.unavailable < coverage.eligible;
        report.coverage.insert(kind.as_str(), coverage);
    }
    let failed_load = report
        .coverage
        .values()
        .any(|coverage| coverage.reason == Some("project_not_loaded"));
    emit(output, report, budget)?;
    if failed_load {
        return Err(
            super::outcome::ReportedLspFailure(LspLiveError::ProjectNotLoaded.to_string()).into(),
        );
    }
    Ok(())
}

fn sweep_language(
    args: &DiagnosticsArgs,
    workspace: &Workspace,
    files: &[&RelativePath],
    report: &mut Sweep<'_>,
    remaining: &mut usize,
    deadline: Instant,
) -> anyhow::Result<Coverage> {
    let mut coverage = Coverage {
        eligible: files.len(),
        ..Coverage::default()
    };
    if Instant::now() >= deadline || *remaining == 0 {
        return Ok(coverage);
    }
    let (_, config, _) = args.live.prepare(&workspace.root, true, false)?;
    let max_bytes = config.limits.max_message_bytes;
    let mut client = match args.live.connect(workspace, config, true, None) {
        Ok(client) => client,
        Err(error) => {
            record_failure(&mut coverage, &error);
            coverage.unavailable = files.len();
            return Ok(coverage);
        }
    };
    for path in files.iter().take(MAX_FILES_PER_LANGUAGE) {
        if Instant::now() >= deadline || *remaining == 0 {
            break;
        }
        let result = (|| -> anyhow::Result<_> {
            let source = read_workspace_file(&workspace.root, path, max_bytes)?;
            client.did_open(path, &source)?;
            let result = client.diagnostics(path)?;
            verify_source_unchanged(&workspace.root, path, &source, max_bytes)?;
            Ok(result)
        })();
        match result {
            Ok(result) => {
                coverage.checked += 1;
                add_file(args, report, remaining, path, result)?;
            }
            Err(error) => {
                coverage.unavailable += 1;
                record_failure(&mut coverage, &error);
            }
        }
    }
    if let Err(error) = client.shutdown() {
        record_failure(&mut coverage, &error.into());
    }
    Ok(coverage)
}

fn record_failure(coverage: &mut Coverage, error: &anyhow::Error) {
    if coverage.reason == Some("project_not_loaded") {
        return;
    }
    let live_error = error.downcast_ref::<LspLiveError>();
    coverage.reason = Some(reason(live_error.and_then(LspLiveError::reason)));
    coverage.message = live_error
        .filter(|error| {
            matches!(
                error,
                LspLiveError::ServerMissingRuntime
                    | LspLiveError::ServerCacheUnwritable
                    | LspLiveError::ProjectNotLoaded
            )
        })
        .map(ToString::to_string);
}

fn add_file(
    args: &DiagnosticsArgs,
    report: &mut Sweep<'_>,
    remaining: &mut usize,
    path: &RelativePath,
    mut result: LspDiagnosticsResult,
) -> anyhow::Result<()> {
    if let Some(severity) = args.severity {
        result
            .diagnostics
            .retain(|item| item.severity == severity.into());
    }
    if result.diagnostics.len() > *remaining {
        result.diagnostics.truncate(*remaining);
        result.truncated = true;
    }
    *remaining -= result.diagnostics.len();
    report.truncated |= result.truncated;
    if !result.diagnostics.is_empty() || result.rejected_diagnostics > 0 {
        let entry_bytes = match report.format {
            OutputFormat::Compact => render_file(&result)?.len() + 1,
            OutputFormat::Json | OutputFormat::Jsonl => {
                serde_json::to_vec(path)?.len() + serde_json::to_vec(&result)?.len() + 1
            }
        };
        if let Some(left) = report.remaining_file_bytes.checked_sub(entry_bytes) {
            report.remaining_file_bytes = left;
            report.files.insert(path.clone(), result);
        } else {
            report.truncated = true;
        }
    }
    Ok(())
}

fn reason(reason: Option<LspReason>) -> &'static str {
    match reason {
        Some(LspReason::Loading) => "loading",
        Some(LspReason::ServerMissingComponent) => "server_missing_component",
        Some(LspReason::ServerMissingRuntime) => "server_missing_runtime",
        Some(LspReason::ServerCacheUnwritable) => "server_cache_unwritable",
        Some(LspReason::ProjectNotLoaded) => "project_not_loaded",
        Some(LspReason::ProjectLoadUnconfirmed) => "project_load_unconfirmed",
        Some(LspReason::NoProject) => "no_project",
        Some(LspReason::ServerCrashed) => "server_crashed",
        Some(LspReason::UnsupportedMethod) => "unsupported_method",
        None => "diagnostics_failed",
    }
}

fn emit(
    output: &mut Output<impl Write>,
    mut report: Sweep<'_>,
    budget: usize,
) -> anyhow::Result<()> {
    loop {
        let format = output.format();
        let mut encoded = Output::new(Vec::new(), format);
        let compact = if matches!(format, crate::output::OutputFormat::Compact) {
            render_compact(&report)?
        } else {
            String::new()
        };
        encoded.emit(
            "rhumbly.workspace-diagnostics.v1",
            &report,
            format_args!("{compact}"),
        )?;
        let bytes = encoded.into_writer();
        if bytes.len() <= budget {
            return output.write_encoded(&bytes);
        }
        report
            .files
            .pop_last()
            .context("workspace diagnostics report metadata exceeds --budget")?;
        report.truncated = true;
    }
}

fn render_compact(report: &Sweep<'_>) -> anyhow::Result<String> {
    use std::fmt::Write as _;
    let mut text = "workspace diagnostics".to_owned();
    if report.truncated {
        text.push_str(" (truncated)");
    }
    for (language, coverage) in &report.coverage {
        write!(
            text,
            "\n{language}: {}/{} checked",
            coverage.checked, coverage.eligible
        )?;
        if let Some(reason) = coverage.reason {
            write!(text, " ({reason}")?;
            if let Some(message) = &coverage.message {
                write!(text, ": {message}")?;
            }
            text.push(')');
        }
    }
    for result in report.files.values() {
        let rendered = render_file(result)?;
        write!(text, "\n{rendered}")?;
    }
    Ok(text)
}

fn render_file(result: &LspDiagnosticsResult) -> anyhow::Result<String> {
    render_value::diagnostics_value(&serde_json::to_value(result)?, OutputFormat::Compact)
}

#[cfg(test)]
mod tests;
