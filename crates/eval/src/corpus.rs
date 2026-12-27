//! Schema validation for pinned public corpus examples. No network access.
use crate::{EvalError, data_file, queries::valid_id};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    repos: Vec<Repository>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Repository {
    pub(crate) id: String,
    pub(crate) url: String,
    pub(crate) sha: String,
    pub(crate) language: String,
    loc_band: String,
    license: String,
}

impl Repository {
    fn valid(&self) -> bool {
        valid_id(&self.id)
            && self.url.strip_prefix("https://").is_some_and(|url| {
                let mut parts = url.split('/');
                parts
                    .next()
                    .is_some_and(|host| host.contains('.') && !host.contains('@'))
                    && parts.next().is_some_and(|part| !part.is_empty())
                    && !url.contains(|character: char| {
                        character.is_whitespace() || character.is_control()
                    })
            })
            && self.sha.len() == 40
            && self
                .sha
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
            && self.sha.bytes().any(|byte| byte != b'0')
            && matches!(
                self.language.as_str(),
                "rust" | "csharp" | "php" | "typescript" | "javascript" | "python" | "go"
            )
            && matches!(self.loc_band.as_str(), "<10k" | "10k" | "100k" | "1M+")
            && !self.license.trim().is_empty()
    }
}

/// Validates the manifest schema and repository pins without cloning anything.
pub fn check_corpus(root: &Path) -> Result<(), EvalError> {
    load_manifest(root).map(|_| ())
}

pub(crate) fn load_manifest(root: &Path) -> Result<Vec<Repository>, EvalError> {
    const LIMIT: usize = 256 * 1024;
    let mut text = String::new();
    data_file(root, Path::new("eval/corpus/repos.toml"))?
        .take((LIMIT + 1) as u64)
        .read_to_string(&mut text)?;
    if text.len() > LIMIT {
        return Err(EvalError::Invalid(
            "corpus manifest exceeds its size limit".into(),
        ));
    }
    let manifest: Manifest = toml::from_str(&text)?;
    if manifest.schema != "rhumbly.eval.corpus.v1" || manifest.repos.is_empty() {
        return Err(EvalError::Invalid(
            "invalid corpus schema or empty manifest".into(),
        ));
    }
    let mut ids = BTreeSet::new();
    for repo in &manifest.repos {
        if !repo.valid() || !ids.insert(repo.id.clone()) {
            return Err(EvalError::Invalid(format!(
                "invalid or duplicate corpus entry {:?}",
                repo.id
            )));
        }
    }
    Ok(manifest.repos)
}

pub(crate) mod cache;
mod fetch;
pub(crate) mod git;
#[cfg(all(test, unix))]
mod tests;

pub(crate) use cache::Cache;
pub use fetch::{FetchRecord, FetchStatus, fetch};

/// Repository selection and optional cache override shared by corpus commands.
#[derive(Default)]
pub struct CorpusOptions {
    /// Manifest identifiers. An empty list selects the full manifest.
    pub repos: Vec<String>,
    /// Absolute cache directory, if overridden.
    pub cache: Option<PathBuf>,
}

impl CorpusOptions {
    pub(crate) fn select(&self, root: &Path) -> Result<Vec<Repository>, EvalError> {
        let repos = load_manifest(root)?;
        for id in &self.repos {
            if !repos.iter().any(|repo| &repo.id == id) {
                return Err(EvalError::Invalid(format!(
                    "unknown corpus repository {id:?}"
                )));
            }
        }
        Ok(repos
            .into_iter()
            .filter(|repo| self.repos.is_empty() || self.repos.contains(&repo.id))
            .collect())
    }
}
