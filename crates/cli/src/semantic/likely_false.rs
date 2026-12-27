//! Findings noted as likely false: JSON keeps them, compact output only counts them (FR-03).

use super::{DiagnosticsArgs, render_value};
use crate::output::OutputFormat;
use rhumbly_adapters::lsp_live::{LspDiagnostic, LspDiagnosticsResult};
use serde_json::Value;

const NOTE_PREFIX: &str = "likely false";

pub(super) trait Finding {
    fn note(&self) -> Option<&str>;

    fn is_likely_false(&self) -> bool {
        self.note()
            .is_some_and(|note| note.starts_with(NOTE_PREFIX))
    }
}

impl Finding for LspDiagnostic {
    fn note(&self) -> Option<&str> {
        self.note
    }
}

/// A finding as a warm language server returns it.
impl Finding for Value {
    fn note(&self) -> Option<&str> {
        self["note"].as_str()
    }
}

impl DiagnosticsArgs {
    pub(super) fn hides_likely_false(&self, format: OutputFormat) -> bool {
        !self.all && matches!(format, OutputFormat::Compact)
    }
}

pub(super) fn count<T: Finding>(findings: &[T]) -> usize {
    findings
        .iter()
        .filter(|item| item.is_likely_false())
        .count()
}

/// Keeps at most `limit` findings and returns how much of the limit they used.
/// With `hide`, the likely false ones are all kept, to be counted, and use none of it.
pub(super) fn limit<T: Finding>(findings: &mut Vec<T>, limit: usize, hide: bool) -> usize {
    let mut used = 0;
    findings.retain(|item| {
        if hide && item.is_likely_false() {
            return true;
        }
        let fits = used < limit;
        used += usize::from(fits);
        fits
    });
    used
}

/// Applies the limit to a one-server report and records how many findings are likely false.
pub(super) fn finish_report(report: &mut Value, max: usize, hide: bool) {
    let Some(findings) = report.get_mut("diagnostics").and_then(Value::as_array_mut) else {
        return;
    };
    let found = findings.len();
    limit(findings, max, hide);
    let cut = findings.len() < found;
    let likely_false = count(findings);
    if cut {
        report["truncated"] = Value::from(true);
    }
    if likely_false > 0 {
        report["likely_false"] = Value::from(likely_false);
    }
}

pub(super) fn none(count: &usize) -> bool {
    *count == 0
}

pub(super) fn footer(count: usize) -> String {
    let findings = if count == 1 { "finding" } else { "findings" };
    format!("{count} likely false {findings} left out (--all shows them)")
}

/// The compact text of a one-server report.
pub(super) fn render(report: &Value, format: OutputFormat, hide: bool) -> anyhow::Result<String> {
    let likely_false = report["diagnostics"]
        .as_array()
        .map_or(0, |findings| count(findings));
    if !hide || likely_false == 0 {
        return render_value::diagnostics_value(report, format);
    }
    let mut shown = report.clone();
    if let Some(findings) = shown["diagnostics"].as_array_mut() {
        findings.retain(|item| !item.is_likely_false());
    }
    let mut text = render_value::diagnostics_value(&shown, format)?;
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(&footer(likely_false));
    Ok(text)
}

/// One file of a sweep, which counts for all files at once. `None` if nothing is left to print.
pub(super) fn sweep_file(
    result: &LspDiagnosticsResult,
    hide: bool,
) -> anyhow::Result<Option<String>> {
    let mut shown = result.clone();
    if hide {
        shown.diagnostics.retain(|item| !item.is_likely_false());
        let emptied = shown.diagnostics.is_empty() && !result.diagnostics.is_empty();
        if emptied && shown.rejected_diagnostics == 0 {
            return Ok(None);
        }
    }
    let value = serde_json::to_value(shown)?;
    render_value::diagnostics_value(&value, OutputFormat::Compact).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn findings() -> Vec<Value> {
        let noted = json!({"note": "likely false: forwarded"});
        let real = json!({"note": null});
        vec![noted.clone(), real.clone(), noted, real.clone(), real]
    }

    #[test]
    fn hidden_findings_leave_the_limit_to_the_shown_ones() {
        let mut hidden = findings();
        assert_eq!(limit(&mut hidden, 2, true), 2);
        assert_eq!((hidden.len(), count(&hidden)), (4, 2));

        let mut shown = findings();
        assert_eq!(limit(&mut shown, 2, false), 2);
        assert_eq!((shown.len(), count(&shown)), (2, 1));
    }
}
