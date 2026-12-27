use super::{FileStatus, FileStatusState, StatusPathsError};
use crate::{IndexError, hashing};
use rhumbly_adapters::{ExtractLimits, unparsed_lines};
use rhumbly_core::{Freshness, Language, RelativePath, language_for_path};
use rhumbly_store::{
    FileRecord, FileState, StoredExtractionStatus, StoredPathExtraction, StoredPathRecord,
};
use rhumbly_workspace::{
    EntryPresence, WalkLimits, Workspace, entry_presence, stamps, stat_regular_file, walk,
};
use std::time::{Duration, Instant};

/// A request can name many broken files. Those beyond this time keep their state without lines.
const PARSE_TIME: Duration = Duration::from_secs(10);

pub(super) struct Evaluator<'a> {
    workspace: &'a Workspace,
    walk_limits: &'a WalkLimits,
    extract_limits: &'a ExtractLimits,
    walked_paths: Option<Vec<RelativePath>>,
    walks: usize,
    rehashed_bytes: u64,
    /// End of the time for parsing files again, over all paths.
    parse_until: Instant,
}

impl<'a> Evaluator<'a> {
    pub(super) fn new(
        workspace: &'a Workspace,
        walk_limits: &'a WalkLimits,
        extract_limits: &'a ExtractLimits,
    ) -> Self {
        Self {
            workspace,
            walk_limits,
            extract_limits,
            walked_paths: None,
            walks: 0,
            rehashed_bytes: 0,
            parse_until: Instant::now() + PARSE_TIME,
        }
    }

    pub(super) fn walks(&self) -> usize {
        self.walks
    }

    pub(super) fn eval_not_indexed(
        &mut self,
        path: &RelativePath,
    ) -> Result<FileStatus, StatusPathsError> {
        let presence = entry_presence(&self.workspace.root, path)
            .map_err(|source| IndexError::io(&self.workspace.root.join(path.as_str()), source))?;
        let lang = language_for_path(path);
        let (freshness, lang, reason) = match presence {
            EntryPresence::Missing => (Freshness::Unavailable, lang, "no such file"),
            EntryPresence::Directory => (Freshness::Unavailable, None, "is a directory"),
            EntryPresence::Other => (Freshness::Unavailable, lang, "ignored or excluded"),
            EntryPresence::RegularFile if self.walk_contains(path)? => {
                (Freshness::Stale, lang, "added since the index")
            }
            EntryPresence::RegularFile => (Freshness::Unavailable, lang, "ignored or excluded"),
        };
        Ok(status(path, FileStatusState::NotIndexed, freshness, lang).with_reason(reason))
    }

    fn walk_contains(&mut self, path: &RelativePath) -> Result<bool, StatusPathsError> {
        if self.walked_paths.is_none() {
            let outcome = walk(self.workspace, self.walk_limits).map_err(IndexError::from)?;
            self.walks += 1;
            self.walked_paths = Some(outcome.files.into_iter().map(|file| file.path).collect());
        }
        Ok(self
            .walked_paths
            .as_ref()
            .is_some_and(|paths| paths.binary_search(path).is_ok()))
    }

    pub(super) fn eval_indexed(
        &mut self,
        record: &StoredPathRecord,
    ) -> Result<FileStatus, StatusPathsError> {
        let path = &record.file.path;
        let lang = language_for_path(path);
        let Ok(Some(metadata)) = stat_regular_file(&self.workspace.root, path) else {
            return Ok(deleted(path, lang));
        };
        let now = stamps(&metadata)
            .map_err(|source| IndexError::io(&self.workspace.root.join(path.as_str()), source))?;
        match record.file.file_state {
            FileState::Unstable => {
                return Ok(
                    status(path, FileStatusState::NotExtracted, Freshness::Stale, lang)
                        .with_reason("unstable"),
                );
            }
            FileState::Oversized => {
                return Ok(if (record.file.size, record.file.mtime_ns) != now {
                    changed(path, lang)
                } else {
                    status(
                        path,
                        FileStatusState::NotExtracted,
                        Freshness::Partial,
                        lang,
                    )
                    .with_reason("oversized")
                });
            }
            FileState::Hashed => {}
        }
        if let (Some(language), Some(extraction)) = (lang, &record.extraction)
            && extraction.status == StoredExtractionStatus::Partial
        {
            return self.eval_partial(&record.file, language, &extraction.extractor);
        }
        if let Some(early) = self.check_hashed_change(&record.file, now, lang)? {
            return Ok(early);
        }
        Ok(classify_hashed(path, lang, record.extraction.as_ref()))
    }

    fn check_hashed_change(
        &mut self,
        file: &FileRecord,
        now: (u64, i64),
        lang: Option<Language>,
    ) -> Result<Option<FileStatus>, StatusPathsError> {
        if (file.size, file.mtime_ns) == now {
            return Ok(None);
        }
        if now.0 > self.walk_limits.max_file_bytes {
            return Ok(Some(changed(&file.path, lang)));
        }
        let max_bytes = self.walk_limits.max_file_bytes;
        match hashing::observe(&self.workspace.root, &file.path, max_bytes) {
            Ok(Some(after)) => {
                self.charge_bytes(after.bytes_read)?;
                if after.changed || file.content_hash != after.hash {
                    Ok(Some(changed(&file.path, lang)))
                } else {
                    Ok(None)
                }
            }
            Ok(None) => Ok(Some(deleted(&file.path, lang))),
            Err(_) => Ok(Some(changed(&file.path, lang))),
        }
    }

    fn eval_partial(
        &mut self,
        file: &FileRecord,
        language: Language,
        extractor: &str,
    ) -> Result<FileStatus, StatusPathsError> {
        let mut bytes = Vec::new();
        let max_bytes = self.walk_limits.max_file_bytes;
        let observed = hashing::observe_with_buffer(
            &self.workspace.root,
            &file.path,
            max_bytes,
            Some(&mut bytes),
        );
        let after = match observed {
            Ok(Some(after)) => after,
            Ok(None) => return Ok(deleted(&file.path, Some(language))),
            Err(_) => return Ok(changed(&file.path, Some(language))),
        };
        self.charge_bytes(after.bytes_read)?;
        if after.changed || file.content_hash != after.hash {
            return Ok(changed(&file.path, Some(language)));
        }
        let limits = ExtractLimits {
            timeout: self
                .extract_limits
                .timeout
                .min(self.parse_until.saturating_duration_since(Instant::now())),
            ..*self.extract_limits
        };
        let out_of_time = limits.timeout.is_zero();
        let (ranges, truncated, reason) = match unparsed_lines(language, &bytes, &limits) {
            Ok(found) if !found.ranges.is_empty() => (found.ranges, found.truncated, None),
            Ok(_) => (Vec::new(), false, Some("extraction limit reached")),
            Err(_) if out_of_time => (Vec::new(), false, Some("parse time limit reached")),
            Err(_) => (Vec::new(), false, None),
        };
        let mut item = status(
            &file.path,
            FileStatusState::Partial,
            Freshness::Partial,
            Some(language),
        )
        .with_extractor(extractor);
        item.unparsed_lines = ranges;
        item.unparsed_truncated = truncated;
        item.reason = reason.map(ToOwned::to_owned);
        Ok(item)
    }

    fn charge_bytes(&mut self, bytes: u64) -> Result<(), StatusPathsError> {
        self.rehashed_bytes = self.rehashed_bytes.saturating_add(bytes);
        if self.rehashed_bytes > self.walk_limits.max_total_bytes {
            return Err(StatusPathsError::Index(IndexError::TotalBytesExceeded(
                self.walk_limits.max_total_bytes,
            )));
        }
        Ok(())
    }
}

fn classify_hashed(
    path: &RelativePath,
    lang: Option<Language>,
    extraction: Option<&StoredPathExtraction>,
) -> FileStatus {
    let Some(language) = lang else {
        return status(path, FileStatusState::TextOnly, Freshness::Fresh, None);
    };
    let Some(extraction) = extraction else {
        return status(
            path,
            FileStatusState::NotExtracted,
            Freshness::Partial,
            Some(language),
        )
        .with_reason("extraction missing");
    };
    let ext = &extraction.extractor;
    match extraction.status {
        StoredExtractionStatus::Ok => status(
            path,
            FileStatusState::Complete,
            Freshness::Fresh,
            Some(language),
        )
        .with_extractor(ext),
        StoredExtractionStatus::Partial => status(
            path,
            FileStatusState::Partial,
            Freshness::Partial,
            Some(language),
        )
        .with_extractor(ext)
        .with_reason("extraction limit reached"),
        StoredExtractionStatus::Failed => status(
            path,
            FileStatusState::NotExtracted,
            Freshness::Partial,
            Some(language),
        )
        .with_extractor(ext)
        .with_reason("extraction failed"),
        StoredExtractionStatus::Timeout => status(
            path,
            FileStatusState::NotExtracted,
            Freshness::Partial,
            Some(language),
        )
        .with_extractor(ext)
        .with_reason("extraction timeout"),
    }
}

fn deleted(path: &RelativePath, lang: Option<Language>) -> FileStatus {
    status(path, FileStatusState::Deleted, Freshness::Stale, lang)
}

fn changed(path: &RelativePath, lang: Option<Language>) -> FileStatus {
    status(path, FileStatusState::Changed, Freshness::Stale, lang)
}

fn status(
    path: &RelativePath,
    state: FileStatusState,
    freshness: Freshness,
    lang: Option<Language>,
) -> FileStatus {
    FileStatus {
        path: path.clone(),
        state,
        freshness,
        language: lang.map(Language::as_str),
        extractor: None,
        unparsed_lines: Vec::new(),
        unparsed_truncated: false,
        reason: None,
    }
}

impl FileStatus {
    fn with_extractor(mut self, extractor: &str) -> Self {
        self.extractor = Some(extractor.to_owned());
        self
    }

    fn with_reason(mut self, reason: &str) -> Self {
        self.reason = Some(reason.to_owned());
        self
    }
}
