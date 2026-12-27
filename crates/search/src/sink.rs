use crate::{
    HitKind, LEXICAL_EXTRACTOR, Provenance, SearchHit, Skipped, budget::Collector, snippet,
};
use grep_matcher::{Match, Matcher};
use grep_regex::RegexMatcher;
use grep_searcher::{Searcher, Sink, SinkMatch};
use rhumbly_core::{ByteRange, Certainty, ContentHash, RelativePath, Revision};
use std::io;

/// The file whose buffer is being searched.
pub(crate) struct FileContext<'a> {
    pub(crate) path: &'a RelativePath,
    pub(crate) hash: ContentHash,
    pub(crate) revision: Option<&'a Revision>,
}

/// Turns each match occurrence into a grounded result for the collector.
pub(crate) struct HitSink<'a> {
    pub(crate) matcher: &'a RegexMatcher,
    pub(crate) file: FileContext<'a>,
    pub(crate) collector: &'a mut Collector,
    pub(crate) skipped: &'a mut Skipped,
}

impl Sink for HitSink<'_> {
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, found: &SinkMatch<'_>) -> Result<bool, io::Error> {
        occurrences(self.matcher, found, |number, offset, line, matched| {
            self.occurrence(number, offset, line, matched)
        })
    }
}

pub(crate) fn occurrences(
    matcher: &RegexMatcher,
    found: &SinkMatch<'_>,
    mut receive: impl FnMut(u64, u64, Option<&str>, Match) -> io::Result<bool>,
) -> io::Result<bool> {
    let first = found
        .line_number()
        .ok_or_else(|| io::Error::other("line numbers are disabled"))?;
    let mut offset = found.absolute_byte_offset();
    for (number, line) in (first..).zip(found.lines()) {
        let content = line.strip_suffix(b"\n").unwrap_or(line);
        let content = content.strip_suffix(b"\r").unwrap_or(content);
        let text = std::str::from_utf8(content).ok();
        let mut outcome = Ok(true);
        matcher
            .find_iter(content, |matched| {
                outcome = receive(number, offset, text, matched);
                matches!(outcome, Ok(true))
            })
            .map_err(io::Error::other)?;
        if !outcome? {
            return Ok(false);
        }
        offset += u64::try_from(line.len()).map_err(io::Error::other)?;
    }
    Ok(true)
}

impl HitSink<'_> {
    fn occurrence(
        &mut self,
        number: u64,
        line_offset: u64,
        text: Option<&str>,
        found: Match,
    ) -> io::Result<bool> {
        if found.is_empty() {
            return Ok(true);
        }
        let Some(text) = text.filter(|text| {
            text.is_char_boundary(found.start()) && text.is_char_boundary(found.end())
        }) else {
            self.skipped.non_utf8_matches += 1;
            return Ok(true);
        };
        if self.collector.is_closed() {
            self.collector.omit();
        } else {
            let hit = self.hit(number, line_offset, text, found)?;
            self.collector.offer(hit);
        }
        Ok(!self.collector.should_stop())
    }

    fn hit(
        &self,
        number: u64,
        line_offset: u64,
        text: &str,
        found: Match,
    ) -> io::Result<SearchHit> {
        let position = |position: usize| u64::try_from(position).map_err(io::Error::other);
        let offset = |index: usize| -> io::Result<u64> {
            line_offset
                .checked_add(position(index)?)
                .ok_or_else(|| io::Error::other("byte offset overflow"))
        };
        let range = ByteRange::new(offset(found.start())?, offset(found.end())?)
            .map_err(io::Error::other)?;
        Ok(SearchHit {
            kind: HitKind::Content,
            path: self.file.path.clone(),
            line: Some(number),
            column: Some(position(found.start())? + 1),
            byte_range: Some(range),
            snippet: Some(snippet::capped(text, found.start(), found.end())),
            provenance: Provenance {
                revision: self.file.revision.cloned(),
                file_hash: Some(self.file.hash),
                extractor: LEXICAL_EXTRACTOR,
                certainty: Certainty::Explicit,
            },
        })
    }
}
