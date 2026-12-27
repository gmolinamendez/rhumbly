//! Candidate channels. Each channel turns task terms into ranked lists of [`Seed`]s through
//! the existing search engine; no retrieval logic lives here.

mod links;
mod relations;
mod symbols;
mod text;

pub(crate) use relations::relationships;
pub(crate) use symbols::symbols;
pub(crate) use text::{lexical, paths};

use crate::{Evidence, Run};
use rhumbly_core::{RelativePath, language_for_path};

/// List weight of a generic, high-degree term.
pub(super) const GENERIC_WEIGHT: f64 = 0.5;

/// Whether the request's language filter admits `path`.
pub(super) fn language_allows(run: &Run<'_>, path: &RelativePath) -> bool {
    run.request
        .language
        .is_none_or(|language| language_for_path(path) == Some(language))
}

/// Evidence from a term-driven channel.
pub(super) fn term_evidence(
    channel: crate::Channel,
    term: &str,
    rank: usize,
    generic: bool,
) -> Evidence {
    let weight = if generic { GENERIC_WEIGHT } else { 1.0 };
    Evidence {
        channel,
        term: Some(term.to_owned()),
        via: None,
        certainty: rhumbly_core::Certainty::Explicit,
        resolution: None,
        rank,
        generic,
        identity: false,
        exact_name: false,
        weight,
    }
}
