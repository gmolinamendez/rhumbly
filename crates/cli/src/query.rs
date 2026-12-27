use crate::{Output, bounded, diagnostics};
use rhumbly_daemon::{DaemonCommand, QueryParams, ResponsePayload};
use rhumbly_search::{
    DEFAULT_BUDGET_BYTES, DEFAULT_LIMIT, DEFAULT_TIMEOUT, MAX_BUDGET_BYTES, MAX_LIMIT,
    query::{MAX_TIMEOUT_MS, Pattern, QueryRequest},
};
use std::{io::Write, path::Path, time::Duration};

#[derive(clap::Args)]
pub(super) struct QueryArgs {
    /// Read-only Cypher query over indexed symbols and relationships.
    #[arg(long = "match", visible_alias = "cypher", value_name = "QUERY")]
    pattern: String,
    /// Require the published generation to match this Git revision.
    #[arg(long)]
    rev: Option<String>,
    /// Maximum number of result rows or matches.
    #[arg(long, default_value_t = DEFAULT_LIMIT, value_parser = |text: &str| bounded(text, MAX_LIMIT))]
    limit: usize,
    /// Hard byte budget for rows or matches, excluding the envelope.
    #[arg(long, default_value_t = DEFAULT_BUDGET_BYTES, value_parser = |text: &str| bounded(text, MAX_BUDGET_BYTES))]
    budget: usize,
    /// Deadline in milliseconds.
    #[arg(long = "timeout", value_name = "MS", default_value_t = DEFAULT_TIMEOUT.as_millis() as u64,
        value_parser = clap::value_parser!(u64).range(1..=MAX_TIMEOUT_MS))]
    timeout_ms: u64,
    /// Fail on a missing generation or extraction, changed HEAD, or a stale examined file.
    #[arg(long)]
    strict: bool,
}

impl QueryArgs {
    pub(super) fn run(self, repo: &Path, output: &mut Output<impl Write>) -> anyhow::Result<()> {
        let timeout = Duration::from_millis(self.timeout_ms);
        let params = QueryParams {
            pattern: self.pattern.clone(),
            revision: self.rev.clone(),
            limit: self.limit,
            budget_bytes: self.budget,
            timeout_ms: self.timeout_ms,
            strict: self.strict,
        };
        match crate::daemon_route::read_graph_command(repo, timeout, DaemonCommand::Query(params))?
        {
            Some(ResponsePayload::Query { fields, compact }) => {
                if fields["truncation"]["reason"] == "query_timeout" {
                    diagnostics::warn_timeout();
                }
                return output.emit("rhumbly.query.v1", fields, format_args!("{compact}"));
            }
            Some(_) => anyhow::bail!("unexpected daemon payload for query command"),
            None => {}
        }
        let request = QueryRequest {
            pattern: Pattern::parse(&self.pattern)?,
            revision: self.rev,
            limit: self.limit,
            budget_bytes: self.budget,
            timeout,
            strict: self.strict,
        };
        let report = rhumbly_search::query::query(repo, &request)?;
        if report.truncation.reason == Some("query_timeout") {
            diagnostics::warn_timeout();
        }
        output.query(&report)
    }
}
