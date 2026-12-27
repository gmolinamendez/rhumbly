use super::runner::{Fixture, json};
use anyhow::{Context, Result, ensure};
use std::time::Duration;

const SEMANTIC_TIMEOUT_SECONDS: u64 = 60;

pub enum ScipFixture {
    Ready(Box<Fixture>),
    Missing(String),
    Failed(String),
}

impl ScipFixture {
    pub fn new(fixture: &Fixture, indexer: &str) -> Self {
        Self::index(fixture, indexer)
            .unwrap_or_else(|error| Self::Failed(one_line(&format!("{error:#}"))))
    }

    fn index(fixture: &Fixture, indexer: &str) -> Result<Self> {
        let fixture = fixture.isolated()?;
        let output = fixture
            .rhumbly()
            .args([
                "index",
                "--semantic",
                "--trust-tool",
                "--semantic-languages",
                fixture.language,
                "--semantic-timeout",
                &SEMANTIC_TIMEOUT_SECONDS.to_string(),
            ])
            .timeout(Duration::from_secs(SEMANTIC_TIMEOUT_SECONDS + 15))
            .output()
            .context("could not execute semantic indexing")?;
        ensure!(
            output.status.success(),
            "semantic indexing exited with {}: {}",
            output.status,
            one_line(&String::from_utf8_lossy(&output.stderr))
        );

        let report = json(&output)?;
        let language = report["semantic"]["languages"]
            .as_array()
            .and_then(|languages| {
                languages
                    .iter()
                    .find(|item| item["language"] == fixture.language)
            })
            .context("semantic index report is missing the selected language")?;
        ensure!(
            language["tool"] == indexer,
            "expected SCIP indexer {indexer}, got {}",
            language["tool"]
        );
        let detail = language["detail"]
            .as_str()
            .unwrap_or("indexer gave no reason");
        match language["status"].as_str() {
            Some("ok") => Ok(Self::Ready(Box::new(fixture))),
            Some("unavailable") => Ok(Self::Missing(one_line(detail))),
            status => {
                let stderr = language["stderr_tail"].as_str().unwrap_or_default();
                let mut reason =
                    format!("{indexer} {}: {detail}", status.unwrap_or("unknown status"));
                if !stderr.is_empty() {
                    reason.push_str(" — ");
                    reason.push_str(stderr);
                }
                Ok(Self::Failed(one_line(&reason)))
            }
        }
    }
}

fn one_line(detail: &str) -> String {
    detail
        .replace(['\r', '\n', '|'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(500)
        .collect()
}
