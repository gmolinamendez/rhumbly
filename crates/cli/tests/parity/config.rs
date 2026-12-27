use anyhow::{Context, Result, ensure};
use rhumbly_core::RelativePath;
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub const LANGUAGES: [&str; 7] = [
    "rust",
    "csharp",
    "php",
    "typescript",
    "javascript",
    "python",
    "go",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub capabilities: Vec<Capability>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub id: String,
    source: String,
    reference_tool: String,
    capability: String,
    scope: Scope,
    pub reason: Option<String>,
    pub rhumbly: String,
    languages: Option<Vec<String>>,
    needs: Option<Needs>,
    milestone: Option<String>,
    #[serde(default)]
    pub reference_bytes: BTreeMap<String, usize>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Needs {
    Named(String),
    Scip(BTreeMap<String, String>),
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Scope {
    In,
    Out,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Pass,
    PassHeavy,
    Unsupported,
    Fail,
    Missing,
    Skip,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    pub status: BTreeMap<String, BTreeMap<String, Status>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    pub source: String,
    pub manifest: String,
    pub symbol: String,
    pub caller: String,
    pub definition_line: usize,
    pub ast_query: String,
    pub call_line: usize,
    pub call_column: usize,
    pub dispatch_symbol: String,
    pub dispatch_caller: String,
    pub dispatch_line: usize,
    pub dispatch_implementation: Option<String>,
    pub dispatch_base: Option<String>,
    pub unused_import: String,
    pub diagnostic_file: String,
    pub diagnostic_line: usize,
    pub route: Option<String>,
    pub route_file: Option<String>,
}

pub fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let input = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    toml::from_str(&input).with_context(|| format!("parse {}", path.display()))
}

impl Inventory {
    pub fn validate(&self) -> Result<()> {
        let mut ids = BTreeSet::new();
        ensure!(!self.capabilities.is_empty(), "empty parity inventory");
        for row in &self.capabilities {
            row.validate().with_context(|| row.id.clone())?;
            ensure!(ids.insert(&row.id), "duplicate capability {}", row.id);
        }
        Ok(())
    }
}

impl Capability {
    pub fn named_need(&self) -> Option<&str> {
        match &self.needs {
            Some(Needs::Named(name)) => Some(name),
            _ => None,
        }
    }

    pub fn scip_indexer(&self, language: &str) -> Option<&str> {
        match &self.needs {
            Some(Needs::Scip(indexers)) => indexers.get(language).map(String::as_str),
            _ => None,
        }
    }

    pub fn applies(&self, language: &str) -> bool {
        self.scope == Scope::In
            && self
                .languages
                .as_ref()
                .is_none_or(|languages| languages.iter().any(|candidate| candidate == language))
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.source.as_str(), "graph" | "ide" | "rhumbly"),
            "invalid source"
        );
        ensure!(
            !self.reference_tool.is_empty()
                && self.id == format!("{}.{}", self.source, self.reference_tool),
            "invalid id"
        );
        ensure!(
            !self.capability.trim().is_empty() && !self.capability.contains('\n'),
            "expected a one-line capability"
        );
        if let Some(Needs::Scip(indexers)) = &self.needs {
            let scip_probe = (self.source == "rhumbly" && self.milestone.as_deref() == Some("M2"))
                || (self.id == "graph.query_graph"
                    && self.source == "graph"
                    && self.milestone.as_deref() == Some("M6"));
            ensure!(
                scip_probe
                    && indexers
                        .keys()
                        .all(|language| LANGUAGES.contains(&language.as_str()))
                    && LANGUAGES.iter().all(|language| {
                        indexers.get(*language).is_some_and(|name| {
                            !name.is_empty()
                                && name
                                    .bytes()
                                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
                        }) == self.applies(language)
                    }),
                "SCIP needs must name one indexer for each in-scope language"
            );
        }
        if self.scope == Scope::Out {
            ensure!(
                self.reason
                    .as_ref()
                    .is_some_and(|reason| !reason.trim().is_empty()),
                "out-of-scope row needs a reason"
            );
        } else {
            ensure!(
                matches!(
                    self.milestone.as_deref(),
                    Some("M2" | "M3" | "M4" | "M5" | "M6" | "M7")
                ),
                "invalid milestone"
            );
        }
        if let Some(languages) = &self.languages {
            ensure!(
                !languages.is_empty()
                    && languages
                        .iter()
                        .all(|language| LANGUAGES.contains(&language.as_str())),
                "invalid language subset"
            );
        }
        ensure!(
            self.reference_bytes
                .keys()
                .all(|language| LANGUAGES.contains(&language.as_str()) && self.applies(language)),
            "reference size outside scope"
        );
        Ok(())
    }
}

impl Baseline {
    pub fn validate(&self, inventory: &Inventory) -> Result<()> {
        // Require a reviewed baseline cell for each applicable capability and language.
        for row in &inventory.capabilities {
            for language in LANGUAGES {
                let present = self
                    .status
                    .get(&row.id)
                    .is_some_and(|cells| cells.contains_key(language));
                ensure!(
                    present == row.applies(language),
                    "baseline scope mismatch for {} / {language}",
                    row.id
                );
            }
        }
        for (id, cells) in &self.status {
            ensure!(
                inventory.capabilities.iter().any(|row| row.id == *id),
                "unknown baseline row {id}"
            );
            ensure!(
                cells
                    .keys()
                    .all(|language| LANGUAGES.contains(&language.as_str())),
                "unknown baseline language in {id}"
            );
        }
        Ok(())
    }
}

impl Expected {
    pub fn validate(&self) -> Result<()> {
        for path in [&self.source, &self.manifest, &self.diagnostic_file]
            .into_iter()
            .chain(self.route_file.as_ref())
        {
            RelativePath::new(path.as_str())
                .with_context(|| format!("invalid fixture path {path:?}"))?;
        }
        for name in [
            &self.symbol,
            &self.caller,
            &self.dispatch_symbol,
            &self.dispatch_caller,
        ] {
            ensure!(
                !name.is_empty()
                    && name
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'),
                "invalid fixture symbol {name:?}"
            );
        }
        ensure!(
            [
                self.definition_line,
                self.call_line,
                self.call_column,
                self.dispatch_line,
                self.diagnostic_line
            ]
            .into_iter()
            .all(|position| position > 0),
            "fixture positions must be one-based"
        );
        ensure!(
            self.route
                .as_ref()
                .is_none_or(|route| route.starts_with('/'))
                && self.route.is_some() == self.route_file.is_some(),
            "invalid route fixture"
        );
        ensure!(
            self.dispatch_implementation.is_some() == self.dispatch_base.is_some(),
            "dispatch implementation and base evidence must be specified together"
        );
        Ok(())
    }
}
