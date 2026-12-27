use super::{Output, OutputFormat, escaped};
use rhumbly_workspace::TargetReport;
use std::{fmt::Write as _, io::Write};

impl<W: Write> Output<W> {
    pub(crate) fn targets(&mut self, report: &TargetReport) -> anyhow::Result<()> {
        let mut compact = String::new();
        if matches!(self.format, OutputFormat::Compact) {
            write!(
                compact,
                "targets: {}{}",
                report.targets.len(),
                if report.truncated { "  truncated" } else { "" }
            )?;
            for target in &report.targets {
                write!(
                    compact,
                    "\n{}:{}..{}  {}  {}  {}  {}",
                    escaped(target.path.as_str()),
                    target.byte_range.start,
                    target.byte_range.end,
                    target.certainty.as_str(),
                    target.kind,
                    escaped(&target.name),
                    escaped(&target.command)
                )?;
            }
        }
        self.emit("rhumbly.targets.v1", report, format_args!("{compact}"))
    }
}
