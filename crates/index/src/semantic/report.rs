use super::{SemanticError, plan::Plan};
use crate::IndexError;
use rhumbly_workspace::Workspace;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct Report {
    pub partial: bool,
    pub languages: Vec<LanguageReport>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Unavailable,
    Skipped,
    Failed,
    Timeout,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Unavailable => "unavailable",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct LanguageReport {
    pub language: &'static str,
    pub tool: &'static str,
    #[serde(serialize_with = "rhumbly_core::serialize_simplified_option")]
    pub executable: Option<PathBuf>,
    #[serde(serialize_with = "rhumbly_core::serialize_simplified_option")]
    pub setup_executable: Option<PathBuf>,
    pub version: Option<String>,
    pub status: Status,
    pub duration_ms: u128,
    pub documents_ingested: usize,
    pub occurrences_ingested: usize,
    pub exit_code: Option<i32>,
    pub stderr_tail: String,
    pub detail: Option<String>,
    pub partial: bool,
}

impl LanguageReport {
    pub(super) fn new(plan: Plan) -> Self {
        Self {
            language: plan.language.as_str(),
            tool: plan.tool(),
            status: Status::Skipped,
            executable: None,
            setup_executable: None,
            version: None,
            duration_ms: 0,
            documents_ingested: 0,
            occurrences_ingested: 0,
            exit_code: None,
            stderr_tail: String::new(),
            detail: Some(
                if plan.no_config {
                    "no tsconfig"
                } else {
                    "no matching manifest"
                }
                .into(),
            ),
            partial: plan.no_config,
        }
    }

    pub(super) fn import(
        &mut self,
        workspace: &Workspace,
        bytes: &[u8],
        generation: crate::GenerationId,
    ) -> Result<(), SemanticError> {
        match crate::scip_ingest::import_scip_bytes(&workspace.root, bytes, Some(generation)) {
            Ok(import) => {
                self.documents_ingested = import.documents_processed;
                self.occurrences_ingested = import.occurrences_imported;
                self.version = self.version.take().or(import.tool_version);
                self.partial |= import.skipped_documents > 0 || import.skipped_occurrences > 0;
            }
            Err(IndexError::SemanticGenerationChanged) => {
                return Err(IndexError::SemanticGenerationChanged.into());
            }
            Err(error) => self.fail(error.to_string()),
        }
        Ok(())
    }

    pub(super) fn timeout(&mut self, step: &str) {
        self.status = Status::Timeout;
        self.detail = Some(format!("{step} exceeded the shared semantic timeout"));
        self.partial = true;
    }

    pub(super) fn fail(&mut self, detail: String) {
        self.status = Status::Failed;
        self.detail = Some(detail);
        self.partial = true;
    }
}

impl Report {
    pub(super) fn from_plans(plans: Vec<Plan>) -> Self {
        let languages: Vec<_> = plans.into_iter().map(LanguageReport::new).collect();
        Self {
            partial: languages.iter().any(|report| report.partial),
            languages,
        }
    }
}
