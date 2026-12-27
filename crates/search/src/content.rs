use crate::{
    Coverage, SearchError, Skipped,
    budget::Collector,
    deadline::Deadline,
    grounding::read_verified,
    sink::{FileContext, HitSink, occurrences},
};
use grep_matcher::Match;
use grep_regex::RegexMatcher;
use grep_searcher::{Searcher, SearcherBuilder, Sink, SinkMatch};
use rhumbly_core::Revision;
use rhumbly_store::{FileRecord, FileState};
use std::{io, path::Path};

/// Verifies each hashed file against its stored digest, then searches its bytes.
pub(crate) fn scan(
    root: &Path,
    revision: Option<&Revision>,
    files: &[FileRecord],
    matcher: &RegexMatcher,
    collector: &mut Collector,
    skipped: &mut Skipped,
    deadline: Deadline,
) -> Result<Coverage, SearchError> {
    let mut searcher = searcher();
    let mut buffer = Vec::new();
    let mut coverage = Coverage::default();
    for (index, record) in files.iter().enumerate() {
        if deadline.expired() {
            collector.time_out();
        }
        if collector.is_closed() {
            leave_unread(&files[index..], &mut coverage, skipped);
            break;
        }
        collector.begin_file();
        let hash = match (record.file_state, record.content_hash) {
            (FileState::Hashed, Some(hash)) => hash,
            (FileState::Oversized, _) => {
                skipped.oversized += 1;
                continue;
            }
            _ => {
                skipped.unstable += 1;
                continue;
            }
        };
        coverage.examined_files += 1;
        if !read_verified(root, record, &hash, &mut buffer) {
            skipped.note_stale(&record.path);
            continue;
        }
        // Matches before a NUL would otherwise be emitted before binary detection triggers.
        if buffer.contains(&0) {
            skipped.binary_files += 1;
            continue;
        }
        let sink = HitSink {
            matcher,
            file: FileContext {
                path: &record.path,
                hash,
                revision,
            },
            collector,
            skipped,
        };
        searcher
            .search_slice(matcher, &buffer, sink)
            .map_err(SearchError::Searcher)?;
    }
    Ok(coverage)
}

/// Tallies files left unread because the result limit or budget closed the search.
fn leave_unread(rest: &[FileRecord], coverage: &mut Coverage, skipped: &mut Skipped) {
    for record in rest {
        match record.file_state {
            FileState::Hashed => coverage.unexamined_files += 1,
            FileState::Oversized => skipped.oversized += 1,
            FileState::Unstable => skipped.unstable += 1,
        }
    }
}

/// The same line search and match offsets as ordinary content search, over already verified bytes.
pub(crate) fn scan_matches(
    searcher: &mut Searcher,
    matcher: &RegexMatcher,
    buffer: &[u8],
    receive: impl FnMut(u64, u64, Option<&str>, Match) -> io::Result<bool>,
) -> Result<(), SearchError> {
    searcher
        .search_slice(matcher, buffer, MatchSink { matcher, receive })
        .map_err(SearchError::Searcher)
}

pub(crate) fn searcher() -> Searcher {
    SearcherBuilder::new().line_number(true).build()
}

struct MatchSink<'a, F> {
    matcher: &'a RegexMatcher,
    receive: F,
}

impl<F: FnMut(u64, u64, Option<&str>, Match) -> io::Result<bool>> Sink for MatchSink<'_, F> {
    type Error = io::Error;

    fn matched(&mut self, _: &Searcher, found: &SinkMatch<'_>) -> io::Result<bool> {
        occurrences(self.matcher, found, &mut self.receive)
    }
}
