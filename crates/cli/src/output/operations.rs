use super::{Output, escaped};
use rhumbly_index::{CheckStatus, DoctorReport, GcReport, HealthStatus};
use std::{fmt::Write as _, io::Write};

impl<W: Write> Output<W> {
    pub(crate) fn doctor(&mut self, report: &DoctorReport) -> anyhow::Result<()> {
        let status = match report.status {
            HealthStatus::Healthy => "healthy",
            HealthStatus::Degraded => "degraded",
            HealthStatus::Unhealthy => "unhealthy",
        };
        let mut compact = format!("doctor: {status}");
        for check in &report.checks {
            let status = match check.status {
                CheckStatus::Ok => "ok",
                CheckStatus::Warn => "warn",
                CheckStatus::Fail => "fail",
            };
            write!(
                compact,
                "\n  {status} {}  {}",
                check.name,
                escaped(&check.message)
            )?;
            if let Some(hint) = check.hint {
                write!(compact, "  ({})", escaped(hint))?;
            }
        }
        if let Some(sizes) = &report.sizes {
            let bytes =
                |size: Option<u64>| size.map_or_else(|| "-".to_owned(), |size| size.to_string());
            write!(
                compact,
                "\n  bytes  db {}  wal {}  shm {}",
                bytes(sizes.database),
                bytes(sizes.wal),
                bytes(sizes.shm)
            )?;
        }
        self.emit("rhumbly.doctor.v1", report, format_args!("{compact}"))
    }

    pub(crate) fn gc(&mut self, report: &GcReport) -> anyhow::Result<()> {
        let action = if report.dry_run {
            "would prune"
        } else {
            "pruned"
        };
        let active = report
            .active_generation
            .map_or_else(|| "-".to_owned(), |generation| generation.to_string());
        self.emit("rhumbly.gc.v1", report, format_args!(
            "gc: {action} {} generations  {} file rows  active {active}  keep {}  vacuum ran {}",
            report.generations, report.file_rows, report.keep_generations, report.vacuum_ran,
        ))
    }
}
