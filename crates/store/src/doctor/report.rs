use crate::GenerationId;
use serde::Serialize;

/// Overall health, ordered by severity.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    /// Every executed check passed.
    #[default]
    Healthy,
    /// The index is absent, incomplete, or has a maintenance issue.
    Degraded,
    /// A check failed.
    Unhealthy,
}

/// Severity of one diagnostic check.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    /// The check passed.
    Ok,
    /// The check found a recoverable issue or could not finish within its budget.
    Warn,
    /// The check found a failure.
    Fail,
}

/// One diagnostic result.
#[derive(Debug, Serialize)]
pub struct Check {
    /// Stable check identifier.
    pub name: &'static str,
    /// Check severity.
    pub status: CheckStatus,
    /// Human-readable result.
    pub message: String,
    /// Suggested recovery, when applicable.
    pub hint: Option<&'static str>,
}

/// On-disk sizes, in bytes. Missing files have no size.
#[derive(Debug, Serialize)]
pub struct FileSizes {
    /// Main database size.
    pub database: Option<u64>,
    /// Write-ahead log size.
    pub wal: Option<u64>,
    /// Shared memory file size.
    pub shm: Option<u64>,
}

/// SQLite page statistics.
#[derive(Debug, Serialize)]
pub struct PageStats {
    /// Number of unused pages.
    pub freelist_count: i64,
    /// Total page count.
    pub page_count: i64,
    /// Bytes per page.
    pub page_size: i64,
}

/// Generation counts from one SQLite snapshot.
#[derive(Debug, Serialize)]
pub struct GenerationSummary {
    /// Currently published generation, if any.
    pub active: Option<GenerationId>,
    /// Generations not pointed to by publication.
    pub inactive: u64,
}

/// Read-only diagnostic results. Unavailable measurements are absent.
#[derive(Debug, Default, Serialize)]
pub struct DoctorReport {
    /// Most severe result among the checks.
    pub status: HealthStatus,
    /// Checks in execution order.
    pub checks: Vec<Check>,
    /// Main database and sidecar sizes.
    pub sizes: Option<FileSizes>,
    /// SQLite journal mode.
    pub journal_mode: Option<String>,
    /// Actual SQLite user version.
    pub schema_version: Option<u32>,
    /// Schema version required by this build.
    pub expected_schema_version: u32,
    /// Generation information for a compatible schema.
    pub generations: Option<GenerationSummary>,
    /// SQLite page counts and page size.
    pub pages: Option<PageStats>,
}

impl DoctorReport {
    pub(super) fn check(
        &mut self,
        name: &'static str,
        status: CheckStatus,
        message: impl Into<String>,
        hint: Option<&'static str>,
    ) {
        self.status = self.status.max(match status {
            CheckStatus::Ok => HealthStatus::Healthy,
            CheckStatus::Warn => HealthStatus::Degraded,
            CheckStatus::Fail => HealthStatus::Unhealthy,
        });
        self.checks.push(Check {
            name,
            status,
            message: message.into(),
            hint,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{CheckStatus, DoctorReport, HealthStatus};

    #[test]
    fn later_successes_cannot_mask_earlier_warnings_or_failures() {
        let mut report = DoctorReport::default();
        report.check("first", CheckStatus::Warn, "warning", None);
        report.check("second", CheckStatus::Ok, "success", None);
        assert_eq!(report.status, HealthStatus::Degraded);

        report.check("third", CheckStatus::Fail, "failure", None);
        report.check("fourth", CheckStatus::Warn, "warning", None);
        assert_eq!(report.status, HealthStatus::Unhealthy);
    }
}
