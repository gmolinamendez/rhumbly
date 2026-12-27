use super::{array, grounded_slice};
use crate::config::{Capability, load};
use anyhow::{Context, Result, bail, ensure};
use rhumbly_adapters::application::LARAVEL_ADAPTER_ID;
use rhumbly_core::RelativePath;
use serde::Deserialize;
use serde_json::Value;
use std::{fs, path::Path};

#[derive(Deserialize)]
struct Truth {
    facts: Vec<ExpectedFact>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedFact {
    path: String,
    category: String,
    name: String,
    target: Option<String>,
    certainty: String,
    source: Option<String>,
    #[serde(default)]
    whole_file: bool,
}

pub(in super::super) fn validate(
    row: &Capability,
    root: &Path,
    truth: &Path,
    report: &Value,
) -> Result<()> {
    ensure!(report["schema"] == "rhumbly.app.v1", "expected app report");
    ensure!(
        report["truncated"] == false && report["freshness"] == "fresh",
        "incomplete Laravel report"
    );
    let category: fn(&str) -> bool = match row.id.as_str() {
        "ide.laravel_get_eloquent_model" => |value| value.starts_with("eloquent_"),
        "ide.laravel_get_blade_component" => |value| value == "blade_component",
        "ide.laravel_get_view_meta" => {
            |value| matches!(value, "view" | "view_reference" | "view_parameter")
        }
        _ => bail!("unknown Laravel probe"),
    };
    let truth: Truth = load(truth)?;
    let mut actual: Vec<_> = array(report, "facts")
        .iter()
        .filter(|fact| fact["category"].as_str().is_some_and(category))
        .collect();
    for expected in truth
        .facts
        .into_iter()
        .filter(|fact| category(&fact.category))
    {
        let path = RelativePath::new(&expected.path)?;
        let source = fs::read_to_string(root.join(path.as_str()))?;
        let witness = if expected.whole_file {
            &*source
        } else {
            expected
                .source
                .as_deref()
                .context("missing source witness")?
        };
        let hash = blake3::hash(source.as_bytes()).to_hex();
        let index = actual
            .iter()
            .position(|fact| {
                expected.matches(fact)
                    && fact["file_hash"].as_str() == Some(hash.as_str())
                    && fact["revision"] == report["revision"]
                    && grounded_slice(&source, &fact["byte_range"]) == Some(witness)
            })
            .with_context(|| {
                format!(
                    "missing grounded {} fact {}",
                    expected.category, expected.name
                )
            })?;
        actual.swap_remove(index);
    }
    ensure!(actual.is_empty(), "unexpected Laravel facts: {actual:?}");
    Ok(())
}

impl ExpectedFact {
    fn matches(&self, fact: &Value) -> bool {
        fact["adapter_id"] == LARAVEL_ADAPTER_ID
            && fact["path"] == self.path
            && fact["category"] == self.category
            && fact["name"] == self.name
            && (match &self.target {
                Some(target) => fact["target"] == *target,
                None => fact["target"].is_null(),
            })
            && fact["certainty"] == self.certainty
    }
}
