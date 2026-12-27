use super::{Output, OutputFormat, escaped, traces::ObservedSection};
use rhumbly_search::impact::ImpactReport;
use rhumbly_store::ObservationList;
use serde::Serialize;
use std::{fmt::Write as _, io::Write};

#[derive(Serialize)]
struct ImpactFields<'a> {
    #[serde(flatten)]
    report: &'a ImpactReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    observed: Option<ObservedSection<'a>>,
}

impl<W: Write> Output<W> {
    pub(crate) fn impact(
        &mut self,
        report: &ImpactReport,
        observed: &ObservationList,
        budget: usize,
    ) -> anyhow::Result<()> {
        let report_size = serde_json::to_vec(report)?.len().saturating_add(1);
        let section = ObservedSection::new(
            observed,
            budget.saturating_sub(report_size.saturating_add(128)),
        )?;
        let section = (!section.is_empty()).then_some(section);
        let fields = ImpactFields {
            report,
            observed: section,
        };
        let mut bytes = match self.format {
            OutputFormat::Compact => {
                compact(report, fields.observed.as_ref(), budget)?.into_bytes()
            }
            OutputFormat::Json if !self.compact_json => {
                let pretty = serde_json::to_vec_pretty(&fields)?;
                if pretty.len() < budget {
                    pretty
                } else {
                    serde_json::to_vec(&fields)?
                }
            }
            OutputFormat::Json | OutputFormat::Jsonl => serde_json::to_vec(&fields)?,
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

fn compact(
    report: &ImpactReport,
    observed: Option<&ObservedSection<'_>>,
    budget: usize,
) -> anyhow::Result<String> {
    let mut text = super::impact_summary::header(
        report.schema,
        &report.base_revision,
        report.freshness,
        &report.test_recommendation,
    );
    for file in &report.changed_files {
        write!(
            text,
            "\nfile {} {}{}",
            file.kind.as_str(),
            escaped(file.path.as_str()),
            if file.binary { " (binary)" } else { "" }
        )?;
    }
    for symbol in &report.changed_symbols {
        let fact = &symbol.definition;
        write!(
            text,
            "\nsymbol {} {} {}:{}..{}{}",
            symbol.kind.as_str(),
            escaped(&fact.qualified_name),
            escaped(fact.path.as_str()),
            fact.provenance.byte_range.start,
            fact.provenance.byte_range.end,
            symbol
                .contract_change
                .map_or(String::new(), |change| format!(" ({})", change.as_str()))
        )?;
    }
    for contract in &report.affected_contracts {
        let evidence = &contract.evidence;
        write!(
            text,
            "\ncontract {} {} {} {}:{}..{} {} {} {} {}",
            contract.kind.as_str(),
            contract.change.as_str(),
            escaped(&contract.symbol),
            escaped(contract.path.as_str()),
            evidence.byte_range.start,
            evidence.byte_range.end,
            evidence.file_hash,
            evidence.revision,
            escaped(&evidence.extractor),
            evidence.certainty.as_str()
        )?;
    }
    for dependent in &report.dependents {
        write!(
            text,
            "\ncaller {} {} ({})",
            escaped(&dependent.name),
            escaped(dependent.path.as_str()),
            dependent.certainty.as_str()
        )?;
        for path in &dependent.impact_paths {
            write!(
                text,
                "\n  {}",
                escaped(&path.changed_symbol.definition.qualified_name)
            )?;
            for link in &path.links {
                let name = link
                    .caller
                    .as_ref()
                    .map_or(&link.name, |caller| &caller.qualified_name);
                write!(
                    text,
                    " → {} ({}, {})",
                    escaped(name),
                    link.certainty.as_str(),
                    escaped(&link.resolver)
                )?;
            }
        }
    }
    for usage in &report.type_usages {
        write!(
            text,
            "\nusage {} {} {} ({})",
            escaped(&usage.qualified_name),
            escaped(usage.path.as_str()),
            escaped(&usage.value_type),
            usage.certainty.as_str()
        )?;
    }
    for test in &report.tests {
        let index = report
            .dependents
            .binary_search_by_key(&test.dependent_key, |dependent| dependent.key)
            .map_err(|_| anyhow::anyhow!("impact test references an unavailable dependent"))?;
        let dependent = &report.dependents[index];
        let reason = match test.reason {
            rhumbly_search::impact::TestReason::Marker => "marker",
            rhumbly_search::impact::TestReason::Path => "path",
        };
        write!(
            text,
            "\ntest {} {} ({reason}, {})",
            escaped(&dependent.name),
            escaped(dependent.path.as_str()),
            dependent.certainty.as_str()
        )?;
    }
    if let Some(observed) = observed {
        text.push('\n');
        text.push_str(&observed.compact());
    }
    super::impact_summary::finish(
        text,
        &report.uncertainty,
        &report.test_recommendation,
        budget,
    )
}
