use crate::{
    bounded, diagnostics,
    output::{Output, OutputFormat},
};
use rhumbly_search::{
    DEFAULT_LIMIT, DEFAULT_TIMEOUT, MAX_LIMIT,
    architecture::{ArchitectureRequest, MAX_MODULES, MAX_TIMEOUT_MS, architecture},
};
use std::{io::Write, path::Path, time::Duration};

#[derive(Clone, Copy, clap::ValueEnum)]
enum Level {
    Module,
}

#[derive(clap::Args)]
pub(crate) struct ArchitectureArgs {
    /// Granularity of suggested modules.
    #[arg(long, value_enum, default_value = "module")]
    level: Level,
    /// Require the published generation to have this Git revision.
    #[arg(long)]
    rev: Option<String>,
    /// Maximum number of modules and edges, each. Defaults to 256 for the compact summary, or 50 for --full, JSON and JSONL.
    #[arg(long, value_parser = |text: &str| bounded(text, MAX_LIMIT))]
    limit: Option<usize>,
    /// Print every module, dependency, cycle, entrypoint, fan-in and fan-out in compact output.
    #[arg(long)]
    full: bool,
    /// Wall-clock query limit in milliseconds.
    #[arg(long = "timeout", value_name = "MS", default_value_t = DEFAULT_TIMEOUT.as_millis() as u64,
        value_parser = clap::value_parser!(u64).range(1..=MAX_TIMEOUT_MS))]
    milliseconds: u64,
    /// Fail when the published index is stale or freshness cannot be checked.
    #[arg(long)]
    strict: bool,
}

impl ArchitectureArgs {
    pub(crate) fn run(self, repo: &Path, output: &mut Output<impl Write>) -> anyhow::Result<()> {
        let Level::Module = self.level;
        let compact_summary = matches!(output.format(), OutputFormat::Compact) && !self.full;
        let limit = self.limit.unwrap_or(if compact_summary {
            MAX_MODULES
        } else {
            DEFAULT_LIMIT
        });
        let report = architecture(
            repo,
            &ArchitectureRequest {
                rev: self.rev,
                limit,
                timeout: Duration::from_millis(self.milliseconds),
                strict: self.strict,
            },
        )?;
        if report.truncation.reasons.contains("query_timeout") {
            diagnostics::warn_timeout();
        }
        output.architecture(&report, self.full)
    }
}
