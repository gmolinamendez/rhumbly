use super::{
    calls,
    sample::{Groups, Location, sample},
    target::{descriptors, target},
};
use crate::{
    EvalError, Kind, Query,
    corpus::Repository,
    scip::{self, Document, Occurrence, PositionEncoding, PositionError, Positions},
    source::read_pinned,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

const MAX_DEFINITIONS: usize = 50;

pub(super) type Excluded = BTreeMap<&'static str, usize>;

#[derive(Serialize)]
pub(super) struct Metadata<'a> {
    schema: &'static str,
    repo: &'a str,
    sha: &'a str,
    language: &'a str,
    tool: &'a str,
    tool_version: String,
    scip_blake3: String,
    seed: u64,
    per_repo: usize,
    definitions_seen: usize,
    candidates: usize,
    sampled: usize,
    call_candidates: usize,
    call_sampled: usize,
    excluded: Excluded,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) setup: Option<super::setup::Setup>,
}

#[derive(Default)]
struct Labels<'a> {
    groups: Groups<'a>,
    /// Targets defined by a method symbol; only these can have call-site queries.
    callable: BTreeMap<&'a str, String>,
    definitions_seen: usize,
    excluded: Excluded,
}

pub(super) fn derive<'a>(
    repo: &'a Repository,
    checkout: &Path,
    bytes: &[u8],
    tool: &'a str,
    version: &'a str,
    seed: u64,
    per_repo: usize,
) -> Result<(Vec<Query>, Metadata<'a>), EvalError> {
    let mut index = scip::decode(bytes)?;
    if tool == "scip-go" {
        scip::typed_ranges::apply(bytes, &mut index)?;
    }
    if tool == "scip-python" {
        // Pyright offsets count UTF-16 units, but scip-python 0.6.8 omits the field.
        for document in &mut index.documents {
            if document.position_encoding == PositionEncoding::Unspecified {
                document.position_encoding = PositionEncoding::Utf16;
            }
        }
    }
    // scip-php has no version flag; its index metadata carries the version instead.
    let version = match (version, index.metadata.tool_version) {
        ("unknown", recorded) if !recorded.trim().is_empty() => recorded.trim(),
        (reported, _) => reported,
    };
    let mut labels = Labels::default();
    for document in &index.documents {
        labels.collect(checkout, document);
    }
    labels.groups.retain(|_, spans| {
        if spans.len() > MAX_DEFINITIONS {
            *labels.excluded.entry("too_many_definitions").or_default() += 1;
            false
        } else {
            true
        }
    });
    let mut call_groups = Groups::new();
    let mut partial_targets = BTreeSet::new();
    for document in &index.documents {
        calls::collect(
            checkout,
            document,
            &labels.callable,
            &mut call_groups,
            &mut partial_targets,
            &mut labels.excluded,
        );
    }
    calls::retain_complete(&mut call_groups, &partial_targets, &mut labels.excluded);
    let candidates = labels.groups.len();
    let call_candidates = call_groups.len();
    let mut queries = sample(
        repo,
        labels.groups,
        Kind::Definition,
        tool,
        version,
        seed,
        per_repo,
    )?;
    let sampled = queries.len();
    queries.extend(sample(
        repo,
        call_groups,
        Kind::CallSites,
        tool,
        version,
        seed,
        per_repo,
    )?);
    let metadata = Metadata {
        schema: "rhumbly.eval.generated_truth.v1",
        repo: &repo.id,
        sha: &repo.sha,
        language: &repo.language,
        tool,
        tool_version: version.to_owned(),
        scip_blake3: blake3::hash(bytes).to_hex().to_string(),
        seed,
        per_repo,
        definitions_seen: labels.definitions_seen,
        candidates,
        sampled,
        call_candidates,
        call_sampled: queries.len() - sampled,
        excluded: labels.excluded,
        setup: None,
    };
    Ok((queries, metadata))
}

impl<'a> Labels<'a> {
    fn collect(&mut self, checkout: &Path, document: &Document<'a>) {
        let definitions = document
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.symbol_roles & 1 != 0);
        let count = definitions.clone().count();
        self.definitions_seen += count;
        if count == 0 {
            return;
        }
        let text = match read_document(checkout, document.relative_path) {
            Ok(text) => text,
            Err(reason) => {
                *self.excluded.entry(reason).or_default() += count;
                return;
            }
        };
        let positions = Positions::new(&text);
        for occurrence in definitions {
            let (name, method, span) = match label(document, &positions, occurrence) {
                Ok(label) => label,
                Err(reason) => {
                    *self.excluded.entry(reason).or_default() += 1;
                    continue;
                }
            };
            if method {
                self.callable.insert(occurrence.symbol, name.clone());
            }
            let spans = self.groups.entry(name).or_default();
            // A 51st unique location is enough to exclude the entire target.
            if spans.len() <= MAX_DEFINITIONS {
                spans.insert(span);
            }
        }
    }
}

pub(super) fn read_document(checkout: &Path, relative_path: &str) -> Result<String, &'static str> {
    read_pinned(checkout, relative_path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            "missing_file"
        } else {
            "unreadable"
        }
    })
}

fn label<'a>(
    document: &Document<'a>,
    positions: &Positions<'_>,
    occurrence: &Occurrence<'a>,
) -> Result<(String, bool, Location<'a>), &'static str> {
    let found = target(&descriptors(occurrence.symbol)?)?;
    let span = location(document, positions, occurrence)?;
    Ok((found.name, found.method, span))
}

/// Converts an occurrence range to a canonical byte location in its document.
pub(super) fn location<'a>(
    document: &Document<'a>,
    positions: &Positions<'_>,
    occurrence: &Occurrence<'a>,
) -> Result<Location<'a>, &'static str> {
    let range = occurrence.range.as_deref().ok_or("invalid_range")?;
    let span = positions
        .range(range, document.position_encoding)
        .map_err(|error| match error {
            PositionError::Invalid => "invalid_range",
            PositionError::Ambiguous => "ambiguous_encoding",
        })?;
    if span.is_empty() {
        return Err("invalid_range");
    }
    Ok((document.relative_path, span.start, span.end))
}
