use super::Output;
use rhumbly_search::query::QueryReport;
use std::io::Write;

impl<W: Write> Output<W> {
    pub(crate) fn query(&mut self, report: &QueryReport) -> anyhow::Result<()> {
        self.emit(
            "rhumbly.query.v1",
            report,
            format_args!("{}", rhumbly_daemon::render_query_text(report)),
        )
    }
}
