use crate::output::escaped;
use rhumbly_core::Language;
use rhumbly_search::{Skipped, symbols::LanguageCoverage};
use std::{collections::BTreeMap, path::Path};

/// What a structural lookup learned about its snapshot, reported on stderr.
pub(super) struct SnapshotNotes<'a> {
    pub(super) skipped: &'a Skipped,
    pub(super) coverage: &'a BTreeMap<Language, LanguageCoverage>,
    pub(super) language: Option<Language>,
    pub(super) index_dir: &'a Path,
    pub(super) timed_out: bool,
}

impl SnapshotNotes<'_> {
    /// Prints warnings for stale files, invalid entries, missing extractions and a deadline.
    pub(super) fn warn(&self) {
        if self.skipped.stale_files > 0 {
            eprintln!(
                "warning: {} indexed files changed since indexing and were excluded from results; run `rhumbly index`",
                self.skipped.stale_files
            );
        }
        if self.skipped.invalid_index_entries > 0 {
            eprintln!(
                "warning: skipped {} invalid index entries; delete {} and run `rhumbly index`",
                self.skipped.invalid_index_entries,
                escaped(&self.index_dir.to_string_lossy())
            );
        }
        for (language, coverage) in self.coverage {
            let missing = coverage.missing();
            if missing > 0 && self.language.is_none_or(|scope| scope == *language) {
                eprintln!(
                    "warning: missing extractions for {missing} of {} {} files; `rhumbly index` helps unless they are over 1 MiB, unreadable or too slow to parse",
                    coverage.files,
                    language.as_str()
                );
            }
        }
        if self.timed_out {
            warn_timeout();
        }
    }
}

/// Tells the user the query stopped at its wall-clock limit.
pub(super) fn warn_timeout() {
    eprintln!("warning: query stopped at its deadline; results are incomplete. Raise --timeout");
}
