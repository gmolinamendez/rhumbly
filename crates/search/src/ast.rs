//! AST queries over hash-verified source from the pinned generation.

use crate::{
    Coverage, HitKind, Provenance, SearchError, SearchHit, SearchRequest, Skipped, VerifiedFiles,
    budget::Collector, deadline::Deadline, snippet, verified::Verified,
};
use rhumbly_adapters::{AdapterError, AstQuery, CaptureStatus, ExtractLimits};
use rhumbly_core::{ByteRange, Certainty, ContentHash, Language, Revision, language_for_path};
use rhumbly_store::{FileRecord, FileState};
use std::{ops::Range, path::Path};

pub(crate) struct AstSearch {
    language: Language,
    query: AstQuery,
}

impl AstSearch {
    pub(crate) fn compile(request: &SearchRequest) -> Result<Self, SearchError> {
        let language = request.language.ok_or(SearchError::AstLanguageRequired)?;
        if request.ignore_case {
            return Err(SearchError::AstIgnoreCase);
        }
        Ok(Self {
            language,
            query: AstQuery::compile(language, &request.pattern)?,
        })
    }

    pub(crate) fn scan(
        &self,
        root: &Path,
        revision: Option<&Revision>,
        files: &[FileRecord],
        collector: &mut Collector,
        skipped: &mut Skipped,
        deadline: Deadline,
    ) -> Result<Coverage, SearchError> {
        let mut verified = VerifiedFiles::new(root, files);
        let mut coverage = Coverage::default();
        let max_bytes = ExtractLimits::default().max_input_bytes as u64;
        for record in files
            .iter()
            .filter(|record| language_for_path(&record.path) == Some(self.language))
        {
            let hash = match (record.file_state, record.content_hash) {
                (FileState::Hashed, Some(hash)) if record.size <= max_bytes => hash,
                (FileState::Hashed, Some(_)) | (FileState::Oversized, _) => {
                    verified.skipped.oversized += 1;
                    continue;
                }
                _ => {
                    verified.skipped.unstable += 1;
                    continue;
                }
            };
            if deadline.expired() {
                collector.time_out();
            }
            if collector.is_closed() {
                coverage.unexamined_files += 1;
                continue;
            }
            coverage.examined_files += 1;
            if verified.load(&record.path, hash) {
                self.scan_file(&mut verified, record, hash, revision, collector, deadline)?;
            }
        }
        *skipped = verified.skipped;
        Ok(coverage)
    }

    fn scan_file(
        &self,
        verified: &mut VerifiedFiles<&Path, &[FileRecord]>,
        record: &FileRecord,
        hash: ContentHash,
        revision: Option<&Revision>,
        collector: &mut Collector,
        deadline: Deadline,
    ) -> Result<(), SearchError> {
        let Some(file) = verified.cache.current() else {
            return Ok(());
        };
        if file.buffer.contains(&0) {
            verified.skipped.binary_files += 1;
            return Ok(());
        }
        let Ok(source) = std::str::from_utf8(&file.buffer) else {
            return Ok(());
        };
        let provenance = Provenance {
            revision: revision.cloned(),
            file_hash: Some(hash),
            extractor: self.query.extractor(),
            certainty: Certainty::Explicit,
        };
        let status = self.query.captures(source, deadline.remaining(), |range| {
            if let Some(hit) = hit(file, source, range, record, &provenance) {
                collector.offer(hit);
            }
            !collector.is_closed()
        });
        match status {
            Err(AdapterError::Timeout) => collector.time_out(),
            Err(error) => return Err(error.into()),
            Ok(CaptureStatus::Capped) => collector.cap_candidates(),
            Ok(CaptureStatus::Stopped) => collector.mark_lower_bound(),
            Ok(CaptureStatus::Complete) => {}
        }
        Ok(())
    }
}

fn hit(
    file: &Verified,
    source: &str,
    range: Range<usize>,
    record: &FileRecord,
    provenance: &Provenance,
) -> Option<SearchHit> {
    source.get(range.clone())?;
    let (line, column) = file.position(range.start)?;
    let line_start = range.start - (column as usize - 1);
    let line_end = file
        .lines
        .get(line as usize)
        .map_or(source.len(), |end| end - 1);
    let text = source.get(line_start..line_end)?;
    let text = text.strip_suffix('\r').unwrap_or(text);
    let start = (range.start - line_start).min(text.len());
    let end = (range.end - line_start).min(text.len());
    Some(SearchHit {
        kind: HitKind::Content,
        path: record.path.clone(),
        line: Some(line),
        column: Some(column),
        byte_range: Some(ByteRange::new(range.start as u64, range.end as u64).ok()?),
        snippet: Some(snippet::capped(text, start, end)),
        provenance: provenance.clone(),
    })
}
