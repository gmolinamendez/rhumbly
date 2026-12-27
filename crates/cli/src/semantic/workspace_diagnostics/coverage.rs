//! What a sweep checked per language, and why the rest is missing.

use crate::output::escaped;
use rhumbly_adapters::lsp_live::{LspLiveError, LspReason};
use rhumbly_core::RelativePath;
use serde::Serialize;
use std::{collections::BTreeSet, fmt::Write as _};

const MAX_UNCHECKED_PATHS: usize = 20;

#[derive(Default, Serialize)]
pub(super) struct Coverage {
    pub(super) eligible: usize,
    pub(super) checked: usize,
    pub(super) unavailable: usize,
    pub(super) reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) message: Option<String>,
    /// The first eligible paths that were not checked.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) unchecked: Vec<RelativePath>,
}

impl Coverage {
    pub(super) fn name_unchecked(
        &mut self,
        files: &[&RelativePath],
        checked: &BTreeSet<&RelativePath>,
    ) {
        self.unchecked = files
            .iter()
            .filter(|path| !checked.contains(*path))
            .take(MAX_UNCHECKED_PATHS)
            .map(|&path| path.clone())
            .collect();
    }

    pub(super) fn record_failure(&mut self, error: &anyhow::Error) {
        if self.reason == Some("project_not_loaded") {
            return;
        }
        let live_error = error.downcast_ref::<LspLiveError>();
        self.reason = Some(reason(live_error.and_then(LspLiveError::reason)));
        self.message = live_error
            .filter(|error| {
                matches!(
                    error,
                    LspLiveError::ServerMissingRuntime
                        | LspLiveError::ServerCacheUnwritable
                        | LspLiveError::ProjectNotLoaded
                )
            })
            .map(ToString::to_string);
    }

    pub(super) fn write_compact(&self, text: &mut String, language: &str) -> std::fmt::Result {
        write!(
            text,
            "\n{language}: {}/{} checked",
            self.checked, self.eligible
        )?;
        if let Some(reason) = self.reason {
            write!(text, " ({reason}")?;
            if let Some(message) = &self.message {
                write!(text, ": {message}")?;
            }
            text.push(')');
        }
        let missing = self.eligible - self.checked;
        if missing > 0 {
            let mut names: Vec<_> = self
                .unchecked
                .iter()
                .map(|path| escaped(path.as_str()))
                .collect();
            if missing > names.len() {
                names.push("...".into());
            }
            write!(text, "\nnot checked ({missing}): {}", names.join(", "))?;
        }
        Ok(())
    }
}

fn reason(reason: Option<LspReason>) -> &'static str {
    match reason {
        Some(LspReason::Loading) => "loading",
        Some(LspReason::ServerMissingComponent) => "server_missing_component",
        Some(LspReason::ServerMissingRuntime) => "server_missing_runtime",
        Some(LspReason::ServerCacheUnwritable) => "server_cache_unwritable",
        Some(LspReason::ProjectNotLoaded) => "project_not_loaded",
        Some(LspReason::ProjectLoadUnconfirmed) => "project_load_unconfirmed",
        Some(LspReason::NoProject) => "no_project",
        Some(LspReason::ServerCrashed) => "server_crashed",
        Some(LspReason::UnsupportedMethod) => "unsupported_method",
        None => "diagnostics_failed",
    }
}
