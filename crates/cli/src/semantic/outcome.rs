use super::Report;
use crate::{
    Output,
    output::{OutputFormat, escaped},
};
use rhumbly_adapters::lsp_live::LspLiveError;
use rhumbly_daemon::{WireSemanticOperation, unavailable_lsp_result};
use serde_json::Value;
use std::io::Write;

pub(super) fn describe(
    result: anyhow::Result<Value>,
    operation: Option<WireSemanticOperation>,
) -> anyhow::Result<Value> {
    match result {
        Err(error) => match error
            .downcast_ref::<LspLiveError>()
            .and_then(LspLiveError::reason)
        {
            Some(reason) => Ok(unavailable_lsp_result(operation, reason)),
            None => Err(error),
        },
        Ok(value) => Ok(value),
    }
}

/// An emitted LSP failure with a machine-readable result already in the output.
#[derive(Debug)]
pub(crate) struct ReportedLspFailure(pub(super) String);

impl std::fmt::Display for ReportedLspFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "language server failed ({})", self.0)
    }
}

impl std::error::Error for ReportedLspFailure {}

pub(super) fn emit(
    output: &mut Output<impl Write>,
    schema: &'static str,
    report: Report<'_, Value>,
    render: impl FnOnce(&Value) -> anyhow::Result<String>,
) -> anyhow::Result<()> {
    let reason = report.result["reason"].as_str();
    let message = report.result["message"].as_str().or(reason);
    let failure = match reason {
        Some("loading") => Some("loading; increase --timeout or use the MCP/daemon warm pool"),
        Some("server_crashed" | "server_missing_component") => reason,
        Some("server_missing_runtime" | "server_cache_unwritable" | "project_not_loaded") => {
            message
        }
        _ => None,
    }
    .map(|message| ReportedLspFailure(escaped(message)));
    let compact = match (output.format(), message) {
        (OutputFormat::Compact, Some(message)) if report.result["unsupported"] != true => {
            escaped(message)
        }
        _ => render(&report.result)?,
    };
    output.emit(schema, report, format_args!("{compact}"))?;
    match failure {
        Some(error) => Err(error.into()),
        None => Ok(()),
    }
}
