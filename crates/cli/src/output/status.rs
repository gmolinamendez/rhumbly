mod paths;

use super::{Output, OutputFormat, escaped, short_revision, status_coverage};
use rhumbly_core::{Freshness, RelativePath, Revision};
use rhumbly_index::{GenerationId, StatusReport};
use rhumbly_workspace::git::GitStatus;
use serde::Serialize;
use std::io::Write;

impl<W: Write> Output<W> {
    pub(crate) fn status(&mut self, report: &StatusReport) -> anyhow::Result<()> {
        self.status_inner(report, None)
    }

    pub(crate) fn status_with_git(
        &mut self,
        report: &StatusReport,
        git: &GitStatus,
    ) -> anyhow::Result<()> {
        self.status_inner(report, Some(git))
    }

    fn status_inner(
        &mut self,
        report: &StatusReport,
        git: Option<&GitStatus>,
    ) -> anyhow::Result<()> {
        let generation = report.generation.map(|id| id.to_string());
        let reason = report.reason.map(|reason| reason.as_str());
        let remedy = report.remedy.as_deref().map(escaped);
        let fields = StatusFields::new(report, git);
        let coverage = match self.format() {
            OutputFormat::Compact => fields.coverage.as_ref().map(status_coverage::compact),
            _ => None,
        };
        let git_summary = git.map_or_else(String::new, |git| {
            format!(
                "  git staged {}  unstaged {}  untracked {}{}",
                git.paths.iter().filter(|path| path.staged).count(),
                git.paths.iter().filter(|path| path.unstaged).count(),
                git.paths.iter().filter(|path| path.untracked).count(),
                if git.truncated { " (truncated)" } else { "" },
            ) + &git
                .notes
                .iter()
                .map(|note| format!("\n  note: {}", escaped(note)))
                .collect::<String>()
        });
        self.emit(
            "rhumbly.status.v1",
            fields,
            format_args!(
                "status: {}{}{}  generation {}  rev {}  +{} ~{} -{}  {} unstable{}{}{}{}{}{}",
                report.freshness.as_str(),
                if reason.is_some() { "  " } else { "" },
                reason.unwrap_or(""),
                generation.as_deref().unwrap_or("-"),
                short_revision(report.revision.as_ref()),
                report.added,
                report.modified,
                report.deleted,
                report.unstable,
                if report.revision_changed {
                    "  revision changed"
                } else {
                    ""
                },
                if remedy.is_some() { "  " } else { "" },
                remedy.as_deref().unwrap_or(""),
                if report.too_deep > 0 {
                    format!("  {} too deep", report.too_deep)
                } else {
                    String::new()
                },
                coverage.as_deref().unwrap_or(""),
                git_summary,
            ),
        )
    }
}

#[derive(Serialize)]
struct StatusFields<'a> {
    freshness: Freshness,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remedy: Option<&'a str>,
    generation: Option<GenerationId>,
    revision: Option<&'a Revision>,
    revision_changed: bool,
    added: usize,
    modified: usize,
    unstable: usize,
    deleted: usize,
    added_paths: &'a [RelativePath],
    modified_paths: &'a [RelativePath],
    deleted_paths: &'a [RelativePath],
    too_deep: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    coverage: Option<status_coverage::CoverageFields<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    staged: Option<Vec<&'a RelativePath>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unstaged: Option<Vec<&'a RelativePath>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    untracked: Option<Vec<&'a RelativePath>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git_truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git_notes: Option<&'a [String]>,
}

impl<'a> StatusFields<'a> {
    fn new(report: &'a StatusReport, git: Option<&'a GitStatus>) -> Self {
        Self {
            freshness: report.freshness,
            reason: report.reason.map(|reason| reason.as_str()),
            remedy: report.remedy.as_deref(),
            generation: report.generation,
            revision: report.revision.as_ref(),
            revision_changed: report.revision_changed,
            added: report.added,
            modified: report.modified,
            unstable: report.unstable,
            deleted: report.deleted,
            added_paths: &report.added_paths,
            modified_paths: &report.modified_paths,
            deleted_paths: &report.deleted_paths,
            too_deep: report.too_deep,
            coverage: report
                .coverage
                .as_ref()
                .map(status_coverage::CoverageFields::from),
            staged: git.map(|git| {
                git.paths
                    .iter()
                    .filter(|path| path.staged)
                    .map(|path| &path.path)
                    .collect()
            }),
            unstaged: git.map(|git| {
                git.paths
                    .iter()
                    .filter(|path| path.unstaged)
                    .map(|path| &path.path)
                    .collect()
            }),
            untracked: git.map(|git| {
                git.paths
                    .iter()
                    .filter(|path| path.untracked)
                    .map(|path| &path.path)
                    .collect()
            }),
            git_truncated: git.map(|git| git.truncated),
            git_notes: git.map(|git| git.notes.as_slice()),
        }
    }
}
