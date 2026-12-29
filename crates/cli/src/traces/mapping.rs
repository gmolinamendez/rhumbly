use super::{
    otlp::RawSpan,
    source::{MAX_SOURCE_BYTES, SourceCache},
    span_name,
};
use rhumbly_core::{ContentHash, RelativePath, without_verbatim_prefix};
use rhumbly_store::{FileRecord, GenerationSymbol, ObservationInput, ObservationList};
use rhumbly_workspace::{WalkLimits, Workspace, open_regular_file, walk};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::Read,
    path::Path,
    time::Instant,
};

const MAX_STALE_CHECK_BYTES: u64 = 64 * 1024 * 1024;

pub(super) fn refresh_stale(
    workspace: &Workspace,
    list: &mut ObservationList,
) -> anyhow::Result<()> {
    let mut checked = BTreeMap::new();
    let mut total_bytes = 0_u64;
    for observation in &mut list.observations {
        let Some(path) = &observation.file_path else {
            continue;
        };
        let Some(expected) = observation.file_hash else {
            observation.stale = true;
            continue;
        };
        let current = if let Some(current) = checked.get(path) {
            *current
        } else {
            let current = current_hash(workspace, path, &mut total_bytes)?;
            checked.insert(path.clone(), current);
            current
        };
        observation.stale |= current != Some(expected);
    }
    Ok(())
}

/// Hashes the current file, or returns `None` when it is missing or too large to verify.
fn current_hash(
    workspace: &Workspace,
    path: &RelativePath,
    total_bytes: &mut u64,
) -> anyhow::Result<Option<ContentHash>> {
    let Some(file) = open_regular_file(&workspace.root, path)? else {
        return Ok(None);
    };
    let size = file.metadata()?.len();
    if size > MAX_SOURCE_BYTES {
        return Ok(None);
    }
    anyhow::ensure!(
        total_bytes.saturating_add(size) <= MAX_STALE_CHECK_BYTES,
        "trace staleness check exceeds its 64 MiB read limit"
    );
    *total_bytes = total_bytes.saturating_add(size);
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Ok(None);
    }
    Ok(Some(ContentHash::new(*blake3::hash(&bytes).as_bytes())))
}

pub(super) fn eligible_paths(workspace: &Workspace) -> anyhow::Result<BTreeSet<RelativePath>> {
    Ok(walk(workspace, &WalkLimits::default())?
        .files
        .into_iter()
        .map(|file| file.path)
        .collect())
}

pub(super) fn requested_paths(
    workspace: &Workspace,
    eligible: &BTreeSet<RelativePath>,
    spans: &[RawSpan],
) -> BTreeSet<RelativePath> {
    spans
        .iter()
        .filter_map(|span| span.file_path.as_deref())
        .filter_map(|path| relative_path(&workspace.root, path))
        .filter(|path| eligible.contains(path))
        .collect()
}

/// Maps every span or fails once `deadline` passes, so no partial trace is recorded.
pub(super) fn map_spans(
    workspace: &Workspace,
    eligible: &BTreeSet<RelativePath>,
    symbols: &[GenerationSymbol],
    files: &[FileRecord],
    spans: Vec<RawSpan>,
    deadline: Instant,
) -> anyhow::Result<Vec<ObservationInput>> {
    let mut seen = HashSet::new();
    let spans = spans
        .into_iter()
        .filter(|span| seen.insert(span.span_id.clone()))
        .collect::<Vec<_>>();
    let file_hashes = files
        .iter()
        .filter_map(|file| file.content_hash.map(|hash| (file.path.clone(), hash)))
        .collect::<BTreeMap<_, _>>();
    let symbols_by_path = symbols.iter().fold(
        BTreeMap::<&str, Vec<&GenerationSymbol>>::new(),
        |mut groups, symbol| {
            groups.entry(&symbol.path).or_default().push(symbol);
            groups
        },
    );
    let mut sources = SourceCache::default();
    let mut mapped = spans
        .into_iter()
        .map(|span| {
            anyhow::ensure!(
                Instant::now() < deadline,
                "trace mapping exceeded its time limit; nothing was recorded"
            );
            map_span(
                workspace,
                &symbols_by_path,
                eligible,
                &file_hashes,
                &mut sources,
                span,
            )
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let source_ids = mapped
        .iter()
        .filter_map(|observation| {
            Some((observation.span_id.clone(), observation.source_id.clone()?))
        })
        .collect::<BTreeMap<_, _>>();
    for observation in &mut mapped {
        observation.target_id = observation
            .parent_span_id
            .as_ref()
            .and_then(|parent| source_ids.get(parent).cloned());
    }
    Ok(mapped)
}

fn map_span(
    workspace: &Workspace,
    symbols: &BTreeMap<&str, Vec<&rhumbly_store::GenerationSymbol>>,
    eligible: &BTreeSet<RelativePath>,
    file_hashes: &BTreeMap<RelativePath, ContentHash>,
    sources: &mut SourceCache,
    span: RawSpan,
) -> anyhow::Result<ObservationInput> {
    let path = span
        .file_path
        .as_deref()
        .and_then(|path| relative_path(&workspace.root, path))
        .filter(|path| eligible.contains(path));
    let hash = path
        .as_ref()
        .and_then(|path| file_hashes.get(path).copied());
    let source = if let Some(path) = path.as_ref() {
        sources.get(workspace, path)?
    } else {
        None
    };
    let bytes_match = source.is_some_and(|source| Some(source.hash) == hash);
    let supplied_hash_matches = span
        .file_hash
        .as_deref()
        .is_none_or(|value| hash.is_some_and(|hash| value.eq_ignore_ascii_case(&hash.to_string())));
    let effective_hash_match = bytes_match && supplied_hash_matches;
    let candidates = path
        .as_ref()
        .and_then(|path| symbols.get(path.as_str()))
        .map_or(&[][..], Vec::as_slice);
    let name_is_safe = candidates.iter().any(|symbol| symbol.name == span.name)
        || span_name::is_safe_identifier(&span.name);
    let (span_name, redactions) = if name_is_safe {
        (span.name, span.redactions)
    } else {
        (
            span_name::REDACTED.to_owned(),
            span.redactions.saturating_add(1),
        )
    };
    let exact = source
        .and_then(|source| source.location(span.line, span.byte_range))
        .map(|(start, end)| {
            candidates
                .iter()
                .filter(|symbol| symbol.start_byte <= start && symbol.end_byte >= end)
                .copied()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let named = span.function.as_deref().map_or_else(Vec::new, |name| {
        candidates
            .iter()
            .filter(|symbol| symbol.name == name)
            .copied()
            .collect()
    });
    let selected = if exact.len() == 1 {
        Some((exact[0], effective_hash_match))
    } else if exact.is_empty() && named.len() == 1 {
        Some((named[0], false))
    } else {
        None
    };
    let (source_id, certainty, extractor, mapped_range) = match selected {
        Some((symbol, true)) => (
            Some(symbol_id(symbol)),
            "inferred",
            symbol.extractor.clone(),
            Some((symbol.start_byte, symbol.end_byte)),
        ),
        Some((symbol, false)) => (
            Some(symbol_id(symbol)),
            "candidate",
            symbol.extractor.clone(),
            Some((symbol.start_byte, symbol.end_byte)),
        ),
        None => (
            None,
            "unresolved",
            "rhumbly.trace.otlp-json/1".to_owned(),
            None,
        ),
    };
    let byte_range =
        mapped_range.or_else(|| source.and_then(|source| source.checked_range(span.byte_range)));
    let line = span.line;
    let (first_seen_ns, last_seen_ns) = (span.start_ns, span.end_ns);
    Ok(ObservationInput {
        span_id: span.span_id,
        parent_span_id: span.parent_span_id,
        span_name,
        source_id,
        target_id: None,
        file_path: path,
        file_hash: hash,
        byte_range,
        line,
        certainty,
        extractor,
        first_seen_ns,
        last_seen_ns,
        redactions,
    })
}

fn symbol_id(symbol: &rhumbly_store::GenerationSymbol) -> String {
    format!(
        "{}:{}:{}:{}:{}",
        symbol.path, symbol.language, symbol.kind, symbol.start_byte, symbol.name
    )
}

fn relative_path(root: &Path, value: &str) -> Option<RelativePath> {
    let path = Path::new(value);
    let value = if path.is_absolute() {
        // The workspace root is canonical, which is verbatim on Windows; traces are not.
        without_verbatim_prefix(path)
            .strip_prefix(without_verbatim_prefix(root))
            .ok()?
            .to_str()?
    } else {
        value
    };
    RelativePath::new(value.replace('\\', "/")).ok()
}

#[cfg(test)]
mod tests;
