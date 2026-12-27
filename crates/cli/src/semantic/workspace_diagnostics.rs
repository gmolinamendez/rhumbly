//! Bounded, file-scoped diagnostic sweep for both push and pull servers.

mod changed;
mod coverage;

use super::{DiagnosticsArgs, likely_false, verify_source_unchanged};
use crate::{Output, output::OutputFormat, symbol::LanguageArg};
use anyhow::{Context, ensure};
use changed::{ChangedPaths, ChangedScope};
use coverage::Coverage;
use rhumbly_adapters::lsp_live::{LspDiagnosticsResult, LspLiveError, read_workspace_file};
use rhumbly_core::{Language, RelativePath, Revision};
use rhumbly_workspace::{WalkLimits, Workspace};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

const DEFAULT_BUDGET: usize = 65_536;
const MAX_FILES_PER_LANGUAGE: usize = 64;
const SWEEP_TIME: Duration = Duration::from_secs(30);
/// Agents wait for a complete answer about their own changes.
const CHANGED_SWEEP_TIME: Duration = Duration::from_secs(120);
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
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<ChangedScope>,
    files: BTreeMap<RelativePath, LspDiagnosticsResult>,
    coverage: BTreeMap<&'static str, Coverage>,
    truncated: bool,
    #[serde(skip)]
    hide_likely_false: bool,
    #[serde(skip_serializing_if = "likely_false::none")]
    likely_false: usize,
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
    let changed = args
        .changed
        .then(|| ChangedPaths::read(&workspace))
        .transpose()?;
    let mut walked = rhumbly_workspace::walk(&workspace, &WalkLimits::default())?;
    let scope = changed
        .as_ref()
        .map(|changed| changed.restrict(&mut walked.files, selected));
    let mut report = Sweep {
        format: output.format(),
        remaining_file_bytes: budget,
        revision: workspace.revision.as_ref(),
        scope,
        files: BTreeMap::new(),
        coverage: BTreeMap::new(),
        truncated: changed.as_ref().is_some_and(|changed| changed.truncated)
            || walked.skipped.unreadable > 0
            || walked.skipped.too_deep > 0,
        hide_likely_false: args.hides_likely_false(output.format()),
        likely_false: 0,
    };
    let window = if args.changed {
        CHANGED_SWEEP_TIME
    } else {
        SWEEP_TIME
    };
    let deadline = Instant::now() + window;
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
        let mut checked = BTreeSet::new();
        let mut coverage = sweep_language(
            &args,
            &workspace,
            &files,
            &mut checked,
            &mut report,
            &mut remaining,
            deadline,
        )?;
        coverage.name_unchecked(&files, &checked);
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

fn sweep_language<'a>(
    args: &DiagnosticsArgs,
    workspace: &Workspace,
    files: &[&'a RelativePath],
    checked: &mut BTreeSet<&'a RelativePath>,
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
            coverage.record_failure(&error);
            coverage.unavailable = files.len();
            return Ok(coverage);
        }
    };
    for &path in files.iter().take(MAX_FILES_PER_LANGUAGE) {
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
                checked.insert(path);
                add_file(args, report, remaining, path, result)?;
            }
            Err(error) => {
                coverage.unavailable += 1;
                coverage.record_failure(&error);
            }
        }
    }
    if let Err(error) = client.shutdown() {
        coverage.record_failure(&error.into());
    }
    Ok(coverage)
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
    let found = result.diagnostics.len();
    let hide = report.hide_likely_false;
    *remaining -= likely_false::limit(&mut result.diagnostics, *remaining, hide);
    result.truncated |= result.diagnostics.len() < found;
    report.truncated |= result.truncated;
    if !result.diagnostics.is_empty() || result.rejected_diagnostics > 0 {
        let entry_bytes = match report.format {
            OutputFormat::Compact => {
                likely_false::sweep_file(&result, hide)?.map_or(0, |text| text.len() + 1)
            }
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

fn emit(
    output: &mut Output<impl Write>,
    mut report: Sweep<'_>,
    budget: usize,
) -> anyhow::Result<()> {
    loop {
        let format = output.format();
        report.likely_false = report
            .files
            .values()
            .map(|result| likely_false::count(&result.diagnostics))
            .sum();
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
        if report.files.pop_last().is_none() {
            // Names of unchecked files go next; their counts stay.
            report
                .coverage
                .values_mut()
                .rev()
                .find_map(|coverage| coverage.unchecked.pop())
                .context("workspace diagnostics report metadata exceeds --budget")?;
        }
        report.truncated = true;
    }
}

fn render_compact(report: &Sweep<'_>) -> anyhow::Result<String> {
    use std::fmt::Write as _;
    let mut text = match &report.scope {
        Some(scope) => scope.header(report.truncated),
        None if report.truncated => "workspace diagnostics (truncated)".to_owned(),
        None => "workspace diagnostics".to_owned(),
    };
    for (language, coverage) in &report.coverage {
        coverage.write_compact(&mut text, language)?;
    }
    for result in report.files.values() {
        if let Some(rendered) = likely_false::sweep_file(result, report.hide_likely_false)? {
            write!(text, "\n{rendered}")?;
        }
    }
    if report.hide_likely_false && report.likely_false > 0 {
        write!(text, "\n{}", likely_false::footer(report.likely_false))?;
    }
    Ok(text)
}

#[cfg(test)]
mod tests;
