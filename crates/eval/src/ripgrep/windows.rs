//! Grounds, merges, and ranks source windows from ripgrep match records.
use crate::{RunFailure, Span};
use rhumbly_core::RelativePath;
use serde::{Deserialize, de::IgnoredAny};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    fs::{self, File},
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

const MAX_SOURCE_BYTES: u64 = 4 * 1024 * 1024;
const CONTEXT_LINES: usize = 3;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Message {
    Match {
        data: MatchData,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct MatchData {
    path: Text,
    line_number: usize,
    absolute_offset: usize,
    #[serde(default)]
    submatches: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

struct Window {
    span: Span,
    matches: usize,
}

pub(super) fn windows(
    root: &Path,
    output: &[u8],
    start: Instant,
    timeout: Duration,
) -> Result<impl Iterator<Item = Span>, RunFailure> {
    let mut files = BTreeMap::new();
    let mut found = Vec::new();
    for line in output
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        if start.elapsed() >= timeout {
            return Err(RunFailure::Timeout);
        }
        let message =
            serde_json::from_slice(line).map_err(|error| RunFailure::Error(error.to_string()))?;
        if let Message::Match { data } = message {
            found.push(ground_match(root, &mut files, data)?);
        }
    }
    Ok(rank(found).into_iter().map(|window| window.span))
}

fn ground_match(
    root: &Path,
    files: &mut BTreeMap<RelativePath, Vec<usize>>,
    data: MatchData,
) -> Result<Window, RunFailure> {
    let text = &data.path.text;
    let path = RelativePath::new(text.strip_prefix("./").unwrap_or(text))
        .map_err(|error| RunFailure::Error(error.to_string()))?;
    let offsets = match files.entry(path.clone()) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => entry.insert(line_offsets(root, &path)?),
    };
    let index = data.line_number.checked_sub(1).ok_or_else(invalid_offset)?;
    if offsets.get(index) != Some(&data.absolute_offset) || index + 1 >= offsets.len() {
        return Err(invalid_offset());
    }
    Ok(Window {
        span: Span {
            path: path.to_string(),
            start_byte: offsets[index.saturating_sub(CONTEXT_LINES)],
            end_byte: offsets[(index + CONTEXT_LINES + 1).min(offsets.len() - 1)],
            enclosing_symbol: None,
        },
        matches: data.submatches.len().max(1),
    })
}

fn rank(mut found: Vec<Window>) -> Vec<Window> {
    found.sort_unstable_by(|left, right| left.span.cmp(&right.span));
    let mut merged: Vec<Window> = Vec::new();
    for window in found {
        if let Some(last) = merged.last_mut().filter(|last| {
            last.span.path == window.span.path && window.span.start_byte <= last.span.end_byte
        }) {
            last.span.end_byte = last.span.end_byte.max(window.span.end_byte);
            last.matches += window.matches;
        } else {
            merged.push(window);
        }
    }
    let bytes = |window: &Window| (window.span.end_byte - window.span.start_byte) as u128;
    merged.sort_unstable_by(|left, right| {
        (right.matches as u128 * bytes(left))
            .cmp(&(left.matches as u128 * bytes(right)))
            .then_with(|| left.span.cmp(&right.span))
    });
    merged
}

fn line_offsets(root: &Path, path: &RelativePath) -> Result<Vec<usize>, RunFailure> {
    let file = fs::canonicalize(root.join(path.as_str()))?;
    if !file.starts_with(root) || !file.metadata()?.is_file() {
        return Err(RunFailure::Error(
            "ripgrep path is outside the fixture or is not a regular file".into(),
        ));
    }
    let mut bytes = Vec::new();
    File::open(file)?
        .take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(RunFailure::Error(
            "ripgrep source exceeds the fixture limit".into(),
        ));
    }
    let mut offsets = vec![0];
    offsets.extend(
        bytes
            .iter()
            .enumerate()
            .filter_map(|(index, byte)| (*byte == b'\n').then_some(index + 1)),
    );
    if offsets.last() != Some(&bytes.len()) {
        offsets.push(bytes.len());
    }
    Ok(offsets)
}

fn invalid_offset() -> RunFailure {
    RunFailure::Error("ripgrep returned an invalid source offset".into())
}
