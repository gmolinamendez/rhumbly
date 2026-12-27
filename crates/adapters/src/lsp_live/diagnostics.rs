//! Grounded LSP diagnostic results.

use super::{
    LspLiveError, LspLocation, LspRange,
    documents::{LoadedSource, bounded_text},
    external::GroundedUri,
};
use rhumbly_core::RelativePath;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ops::Deref;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// The normalized severity reported by the language server.
pub enum LspDiagnosticSeverity {
    Error,
    Warning,
    Info,
    Hint,
}

impl LspDiagnosticSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
            Self::Hint => "hint",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// How the server supplied the diagnostic report.
pub enum LspDiagnosticOrigin {
    Pull,
    Push,
}

#[derive(Clone, Debug, Serialize)]
/// Grounded diagnostics for one workspace document.
pub struct LspDiagnosticsResult {
    pub diagnostics: Vec<LspDiagnostic>,
    pub rejected_diagnostics: usize,
    /// None if neither a pull report nor a matching notification arrived.
    pub source: Option<LspDiagnosticOrigin>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsupported: bool,
}

#[derive(Clone, Debug, Serialize)]
/// One diagnostic tied to a validated workspace source range.
pub struct LspDiagnostic {
    #[serde(flatten)]
    pub location: LspLocation,
    pub severity: LspDiagnosticSeverity,
    pub code: Option<String>,
    pub source: Option<String>,
    pub message: String,
    /// Known framework behavior that contradicts the report. The report itself is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'static str>,
}

impl Deref for LspDiagnostic {
    type Target = LspLocation;

    fn deref(&self) -> &Self::Target {
        &self.location
    }
}

pub(super) fn ground_diagnostics(
    path: &RelativePath,
    source: &LoadedSource,
    items: &[Value],
    origin: Option<LspDiagnosticOrigin>,
    limit: usize,
) -> Result<LspDiagnosticsResult, LspLiveError> {
    if limit == 0 {
        return Ok(LspDiagnosticsResult {
            diagnostics: Vec::new(),
            rejected_diagnostics: 0,
            source: origin,
            truncated: !items.is_empty(),
            unsupported: false,
        });
    }
    let raw_cap = limit.saturating_mul(4).max(4096);
    let mut truncated = items.len() > raw_cap;
    let bounded = &items[..items.len().min(raw_cap)];
    let target = GroundedUri::Workspace(path.clone());
    let mut diagnostics: Vec<_> = bounded
        .iter()
        .filter_map(|item| ground_one(&target, source, item))
        .collect();
    let rejected_diagnostics = bounded.len() - diagnostics.len();
    diagnostics.sort_by(|left, right| diagnostic_key(left).cmp(&diagnostic_key(right)));
    if diagnostics.len() > limit {
        diagnostics.truncate(limit);
        truncated = true;
    }
    Ok(LspDiagnosticsResult {
        diagnostics,
        rejected_diagnostics,
        source: origin,
        truncated,
        unsupported: false,
    })
}

pub(super) fn diagnostic_key(
    diagnostic: &LspDiagnostic,
) -> (
    bool,
    &str,
    u64,
    u64,
    LspDiagnosticSeverity,
    Option<&str>,
    Option<&str>,
    &str,
) {
    (
        diagnostic.external,
        diagnostic.display_path(),
        diagnostic.byte_range.start(),
        diagnostic.byte_range.end(),
        diagnostic.severity,
        diagnostic.code.as_deref(),
        diagnostic.source.as_deref(),
        &diagnostic.message,
    )
}

pub(super) fn ground_one(
    target: &GroundedUri,
    source: &LoadedSource,
    item: &Value,
) -> Option<LspDiagnostic> {
    let range: LspRange = serde_json::from_value(item["range"].clone()).ok()?;
    let severity = match item.get("severity").filter(|value| !value.is_null()) {
        None => LspDiagnosticSeverity::Error,
        Some(value) => match value.as_u64()? {
            1 => LspDiagnosticSeverity::Error,
            2 => LspDiagnosticSeverity::Warning,
            3 => LspDiagnosticSeverity::Info,
            4 => LspDiagnosticSeverity::Hint,
            _ => return None,
        },
    };
    let code = item["code"]
        .as_str()
        .map(|code| bounded_text(code, 128))
        .or_else(|| item["code"].as_i64().map(|code| code.to_string()));
    Some(LspDiagnostic {
        location: source.target_location(target, range)?,
        severity,
        code,
        source: item["source"]
            .as_str()
            .map(|source| bounded_text(source, 128)),
        message: bounded_text(item["message"].as_str()?, 2048),
        note: None,
    })
}
