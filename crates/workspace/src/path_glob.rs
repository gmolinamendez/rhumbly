//! Match an individual glob against workspace-relative paths.

use ignore::overrides::{Override, OverrideBuilder};
use rhumbly_core::RelativePath;

/// A root-anchored glob over repository-relative paths.
#[derive(Clone, Debug)]
pub struct PathGlob(Override);

impl PathGlob {
    /// Compiles a glob using the workspace walker's gitignore pattern syntax.
    pub fn compile(pattern: &str) -> Result<Self, ignore::Error> {
        // A leading slash anchors the pattern and makes leading ! and # literal.
        let matcher = OverrideBuilder::new("")
            .add(&format!("/{pattern}"))?
            .build()?;
        Ok(Self(matcher))
    }

    /// Whether the glob includes this file path.
    pub fn matches(&self, path: &RelativePath) -> bool {
        self.matches_str(path.as_str())
    }

    fn matches_str(&self, path: &str) -> bool {
        self.0.matched(path, false).is_whitelist()
    }
}

/// Longest accepted path filter in bytes.
const MAX_FILTER_BYTES: usize = 4096;

/// A workspace-relative file, directory or root-anchored glob.
#[derive(Clone, Debug)]
pub struct PathFilter {
    original: String,
    literal: String,
    glob: PathGlob,
}

/// The filter is empty, too long, not a valid glob, or could leave the workspace.
#[derive(Debug, thiserror::Error)]
#[error("invalid relative path filter")]
pub struct InvalidPathFilter;

impl std::str::FromStr for PathFilter {
    type Err = InvalidPathFilter;

    fn from_str(pattern: &str) -> Result<Self, Self::Err> {
        if pattern.is_empty()
            || pattern.len() > MAX_FILTER_BYTES
            || pattern.starts_with('/')
            || pattern.contains(['\0', '\\'])
            || pattern.split('/').any(|segment| segment == "..")
        {
            return Err(InvalidPathFilter);
        }
        let literal = pattern.trim_start_matches("./").trim_end_matches('/');
        let literal = if literal.is_empty() { "." } else { literal };
        Ok(Self {
            original: pattern.to_owned(),
            literal: literal.to_owned(),
            glob: PathGlob::compile(literal).map_err(|_| InvalidPathFilter)?,
        })
    }
}

impl PathFilter {
    /// The filter as it was written.
    pub fn original(&self) -> &str {
        &self.original
    }

    /// Whether the filter selects this file.
    pub fn matches(&self, path: &RelativePath) -> bool {
        self.matches_str(path.as_str())
    }

    /// Whether the filter is `.`, which selects the whole workspace.
    pub fn includes_root(&self) -> bool {
        self.literal == "."
    }

    /// [`Self::matches`] for a path that is already known to be workspace-relative.
    pub fn matches_str(&self, path: &str) -> bool {
        self.includes_root()
            || self.literal == path
            || path
                .strip_prefix(&self.literal)
                .is_some_and(|suffix| suffix.starts_with('/'))
            || self.glob.matches_str(path)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::PathFilter;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn a_directory_selects_exactly_its_own_components(
            directory in "[a-z]{1,4}(/[a-z]{1,4}){0,2}",
            other in "[a-z]{1,4}(/[a-z]{1,4}){0,3}",
        ) {
            let filter: PathFilter = directory.parse().expect("directory filter");
            let inside = format!("{directory}/{other}");
            let sibling = format!("{directory}x/{other}");
            prop_assert!(filter.matches_str(&inside));
            prop_assert!(!filter.matches_str(&sibling));
            prop_assert_eq!(
                filter.matches_str(&other),
                other == directory || other.starts_with(&format!("{directory}/"))
            );
        }

        #[test]
        fn arbitrary_filters_never_accept_an_escape(pattern in any::<String>()) {
            let escapes = pattern.starts_with('/') || pattern.split('/').any(|part| part == "..");
            prop_assert!(!escapes || pattern.parse::<PathFilter>().is_err());
        }
    }
}
