use super::{Output, OutputFormat};
use rhumbly_search::export::{ExportRecord, ExportReport, ExportSnapshot};
use serde::Serialize;
use std::io::Write;

const SCHEMA: &str = "rhumbly.export.v1";

#[derive(Serialize)]
struct ExportFields<'a> {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    record_type: Option<&'static str>,
    snapshot: &'a ExportSnapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    results: Option<&'a [ExportRecord]>,
    truncation: ExportTruncation,
}

#[derive(Serialize)]
struct ExportTruncation {
    truncated: bool,
    reason: Option<&'static str>,
}

impl<W: Write> Output<W> {
    pub(crate) fn export(&mut self, report: &ExportReport) -> anyhow::Result<()> {
        let jsonl = matches!(self.format, OutputFormat::Jsonl);
        let fields = ExportFields {
            record_type: jsonl.then_some("snapshot"),
            snapshot: &report.snapshot,
            results: (!jsonl).then_some(report.results.as_slice()),
            truncation: ExportTruncation {
                truncated: report.reason.is_some(),
                reason: report.reason.map(|reason| reason.as_str()),
            },
        };
        self.emit(SCHEMA, fields, format_args!(""))?;
        if jsonl {
            for record in &report.results {
                self.emit(SCHEMA, record, format_args!(""))?;
            }
        }
        Ok(())
    }
}
