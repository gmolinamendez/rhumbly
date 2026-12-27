use super::{Output, OutputFormat, escaped};
use rhumbly_search::impact::{AffectedTests, Recommendation, TestReason};
use std::{fmt::Write as _, io::Write};

impl<W: Write> Output<W> {
    pub(crate) fn affected(&mut self, report: &AffectedTests, budget: usize) -> anyhow::Result<()> {
        let mut bytes = match self.format {
            OutputFormat::Compact => compact(report, budget)?.into_bytes(),
            OutputFormat::Json if !self.compact_json => {
                let pretty = serde_json::to_vec_pretty(report)?;
                if pretty.len() < budget {
                    pretty
                } else {
                    serde_json::to_vec(report)?
                }
            }
            OutputFormat::Json | OutputFormat::Jsonl => serde_json::to_vec(report)?,
        };
        bytes.push(b'\n');
        anyhow::ensure!(
            bytes.len() <= budget,
            "impact byte budget cannot fit the report"
        );
        self.writer.write_all(&bytes)?;
        self.writer.flush()?;
        Ok(())
    }
}

fn compact(report: &AffectedTests, budget: usize) -> anyhow::Result<String> {
    let mut text = super::impact_summary::header(
        report.schema,
        &report.base_revision,
        report.freshness,
        &report.test_recommendation,
    );
    for test in &report.tests {
        let reason = match test.reason {
            TestReason::Marker => "marker",
            TestReason::Path => "path",
        };
        write!(
            text,
            "\ntest {} {} ({reason}, {})",
            escaped(&test.name),
            escaped(test.path.as_str()),
            test.certainty.as_str()
        )?;
    }
    write!(
        text,
        "\nrecommendation {}",
        match report.recommendation {
            Recommendation::ReportedTests => "reported_tests",
            Recommendation::FullSuite => "full_suite",
        }
    )?;
    super::impact_summary::finish(
        text,
        &report.uncertainty,
        &report.test_recommendation,
        budget,
    )
}
