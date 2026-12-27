use crate::{
    MAX_LIMIT, MAX_TIMEOUT_SECS, bounded, diagnostics,
    output::{Output, OutputFormat},
};
use rhumbly_search::{
    TruncationReason,
    export::{DEFAULT_TIMEOUT_MS, ExportRequest, export},
};
use std::{io::Write, path::Path, time::Duration};

#[derive(clap::Args)]
pub(super) struct ExportArgs {
    /// Require the published generation to match this Git revision.
    #[arg(long)]
    rev: Option<String>,

    /// Maximum total file, symbol and reference records.
    #[arg(long, default_value_t = MAX_LIMIT, value_parser = |text: &str| bounded(text, MAX_LIMIT))]
    limit: usize,

    /// Time limit for collecting the snapshot, in milliseconds.
    #[arg(long, value_name = "MS", default_value_t = DEFAULT_TIMEOUT_MS, value_parser = clap::value_parser!(u64).range(1..=MAX_TIMEOUT_SECS * 1000))]
    timeout: u64,

    /// Refuse a stale snapshot or one whose freshness could not be checked.
    #[arg(long)]
    strict: bool,
}

impl ExportArgs {
    pub(super) fn run(self, repo: &Path, output: &mut Output<impl Write>) -> anyhow::Result<()> {
        anyhow::ensure!(
            !matches!(output.format(), OutputFormat::Compact),
            "export requires --format jsonl or json"
        );
        let report = export(
            repo,
            &ExportRequest {
                revision: self.rev.as_deref(),
                limit: self.limit,
                timeout: Duration::from_millis(self.timeout),
                strict: self.strict,
            },
        )?;
        if report.reason == Some(TruncationReason::QueryTimeout) {
            diagnostics::warn_timeout();
        }
        output.export(&report)
    }
}
