//! Shared source scope and relevance span validation.
use crate::{EvalError, Query, Span};
use rhumbly_core::{RelativePath, language_for_path};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read},
    path::Path,
};

pub(crate) const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;

pub(crate) trait Source {
    fn root(&self) -> &Path;
    fn truth(&self, query: &Query) -> Result<Vec<Span>, EvalError>;
    fn languages(&self, query: &Query) -> BTreeSet<&'static str>;
}

pub(crate) fn truth<'a>(
    query: &Query,
    mut read: impl FnMut(&str) -> Result<std::borrow::Cow<'a, str>, EvalError>,
) -> Result<Vec<Span>, EvalError> {
    let mut spans = Vec::with_capacity(query.relevant.len());
    let mut previous = None;
    for label in &query.relevant {
        if previous
            .as_ref()
            .is_none_or(|(path, _)| *path != &label.path)
        {
            previous = Some((&label.path, read(&label.path)?));
        }
        let Some((_, text)) = &previous else {
            return query.invalid("relevance source is absent");
        };
        let start = label.start_byte.unwrap_or(0);
        let end = label.end_byte.unwrap_or(text.len());
        if start >= end || text.get(start..end).is_none() {
            return query.invalid("relevance range is outside source or splits a UTF-8 character");
        }
        spans.push(Span {
            path: label.path.clone(),
            start_byte: start,
            end_byte: end,
            enclosing_symbol: None,
        });
    }
    Ok(spans)
}

pub(crate) fn languages<'a>(paths: impl IntoIterator<Item = &'a String>) -> BTreeSet<&'static str> {
    paths
        .into_iter()
        .filter_map(|path| language_for_path(&RelativePath::new(path).ok()?))
        .map(|language| language.as_str())
        .collect()
}

pub(crate) fn read_pinned(root: &Path, relative: &str) -> io::Result<String> {
    let relative = RelativePath::new(relative).map_err(io::Error::other)?;
    if relative
        .as_str()
        .split('/')
        .any(|part| part.eq_ignore_ascii_case(".git"))
    {
        return Err(io::Error::other("Git metadata is outside corpus source"));
    }
    let path = root.join(relative.as_str());
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file()
        || metadata.len() > MAX_SOURCE_BYTES as u64
        || path.canonicalize()? != path
    {
        return Err(io::Error::other(
            "expected a bounded local regular source file",
        ));
    }
    let mut text = String::new();
    File::open(path)?
        .take((MAX_SOURCE_BYTES + 1) as u64)
        .read_to_string(&mut text)?;
    if text.len() > MAX_SOURCE_BYTES {
        return Err(io::Error::other("source exceeds its size limit"));
    }
    Ok(text)
}

pub(crate) struct Checkout<'a>(pub(crate) &'a Path);

impl Source for Checkout<'_> {
    fn root(&self) -> &Path {
        self.0
    }

    fn truth(&self, query: &Query) -> Result<Vec<Span>, EvalError> {
        truth(query, |path| {
            read_pinned(self.root(), path)
                .map(std::borrow::Cow::Owned)
                .map_err(|error| {
                    EvalError::Invalid(format!(
                        "query {:?} relevance file {path:?}: {error}",
                        query.id
                    ))
                })
        })
    }

    fn languages(&self, query: &Query) -> BTreeSet<&'static str> {
        languages(query.relevant.iter().map(|label| &label.path))
    }
}
