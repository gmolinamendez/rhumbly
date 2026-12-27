//! Bounded source-only snapshots shared by the development runners.
use crate::{
    EvalError, Query, Span,
    scratch::Scratch,
    source::{self, MAX_SOURCE_BYTES, Source},
};
use rhumbly_core::{RelativePath, language_for_path};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Read,
    path::Path,
};

const MAX_ENTRIES: usize = 512;
const MAX_DEPTH: usize = 16;

pub(crate) struct Fixture {
    scratch: Scratch,
    files: BTreeMap<String, String>,
}

impl Fixture {
    pub(crate) fn snapshot(root: &Path, name: &str) -> Result<Self, EvalError> {
        let base = root.join("eval/fixtures");
        let source = base.join(name);
        let canonical = source.canonicalize()?;
        if canonical != source || !canonical.is_dir() {
            return Err(EvalError::Invalid(format!(
                "fixture {name:?} must be a local directory"
            )));
        }
        let scratch = Scratch::create()?;
        let mut fixture = Self {
            scratch,
            files: BTreeMap::new(),
        };
        let mut remaining = (MAX_ENTRIES, MAX_SOURCE_BYTES);
        fixture.copy_directory(&source, "", 0, &mut remaining)?;
        if fixture.files.is_empty() {
            return Err(EvalError::Invalid(format!(
                "fixture {name:?} has no supported source files"
            )));
        }
        Ok(fixture)
    }

    fn copy_directory(
        &mut self,
        directory: &Path,
        prefix: &str,
        depth: usize,
        remaining: &mut (usize, usize),
    ) -> Result<(), EvalError> {
        if depth > MAX_DEPTH {
            return Err(limit_error());
        }
        for entry in fs::read_dir(directory)? {
            remaining.0 = remaining.0.checked_sub(1).ok_or_else(limit_error)?;
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(EvalError::Invalid(format!(
                    "symlink in fixture: {:?}",
                    entry.path()
                )));
            }
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| EvalError::Invalid("non-UTF-8 fixture path".into()))?;
            if name.starts_with('.') || secret_name(name) {
                continue;
            }
            let relative = RelativePath::new(format!("{prefix}{name}"))
                .map_err(|error| EvalError::Invalid(error.to_string()))?;
            if kind.is_dir() {
                self.copy_directory(&entry.path(), &format!("{relative}/"), depth + 1, remaining)?;
            } else if kind.is_file() && language_for_path(&relative).is_some() {
                self.copy_file(&entry.path(), relative, &mut remaining.1)?;
            }
        }
        Ok(())
    }

    fn copy_file(
        &mut self,
        source: &Path,
        relative: RelativePath,
        remaining: &mut usize,
    ) -> Result<(), EvalError> {
        let mut text = String::new();
        File::open(source)?
            .take((*remaining + 1) as u64)
            .read_to_string(&mut text)?;
        *remaining = remaining.checked_sub(text.len()).ok_or_else(limit_error)?;
        let destination = self.root().join(relative.as_str());
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(destination, &text)?;
        self.files.insert(relative.to_string(), text);
        Ok(())
    }
}

impl Source for Fixture {
    fn root(&self) -> &Path {
        self.scratch.path()
    }

    fn truth(&self, query: &Query) -> Result<Vec<Span>, EvalError> {
        source::truth(query, |path| match self.files.get(path) {
            Some(text) => Ok(std::borrow::Cow::Borrowed(text)),
            None => query.invalid("relevance path is absent from the fixture"),
        })
    }

    fn languages(&self, query: &Query) -> BTreeSet<&'static str> {
        if query.relevant.is_empty() {
            source::languages(self.files.keys())
        } else {
            source::languages(query.relevant.iter().map(|label| &label.path))
        }
    }
}

fn secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "secrets.",
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "terraform.tfstate",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

fn limit_error() -> EvalError {
    EvalError::Invalid("fixture exceeds its source, entry or depth limit".into())
}
