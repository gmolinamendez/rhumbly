//! Current syntax for changed files whose published ranges can no longer be used.

use super::{
    ImpactReport,
    symbols::{Source, extracted_row},
};
use crate::{deadline::Deadline, read_verified};
use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Language, RelativePath, language_for_path};
use rhumbly_store::{
    CallReference, CallSnapshot, FileRecord, FileState, ReferenceScan, StoredReference,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

mod aliases;
pub(crate) use aliases::ImportAlias;

const CALL_CAP: usize = 20_000;

pub(crate) struct Overlay {
    pub(crate) files: Vec<FileRecord>,
    replaced: BTreeSet<RelativePath>,
    calls: Vec<CallReference>,
    aliases: BTreeMap<(RelativePath, String), Vec<ImportAlias>>,
    current_imports: Vec<rhumbly_store::StoredImport>,
}

impl Overlay {
    pub(super) fn collect(
        root: &Path,
        snapshot: &CallSnapshot<'_>,
        deadline: Deadline,
        report: &mut ImpactReport,
    ) -> Self {
        let mut overlay = Self {
            files: snapshot.files.clone(),
            replaced: BTreeSet::new(),
            calls: Vec::new(),
            aliases: BTreeMap::new(),
            current_imports: Vec::new(),
        };
        let mut incomplete = false;
        for change in &report.changed_files {
            if deadline.expired() || overlay.calls.len() == CALL_CAP {
                incomplete = true;
                break;
            }
            let (Some(language), Some(after)) = (language_for_path(&change.path), &change.after)
            else {
                continue;
            };
            let Ok(hash) = after.file_hash.parse() else {
                continue;
            };
            let index = overlay
                .files
                .binary_search_by(|file| file.path.cmp(&change.path));
            if index.is_ok_and(|index| overlay.files[index].content_hash == Some(hash)) {
                continue;
            }
            let record = FileRecord {
                path: change.path.clone(),
                size: after.byte_range.end,
                mtime_ns: 0,
                content_hash: Some(hash),
                file_state: FileState::Hashed,
            };
            incomplete |= !overlay.add(root, record, language, index, deadline);
        }
        if incomplete {
            report.truncate("worktree_calls_incomplete");
        }
        overlay.collect_aliases(snapshot, deadline, report);
        overlay
    }

    fn add(
        &mut self,
        root: &Path,
        record: FileRecord,
        language: Language,
        index: Result<usize, usize>,
        deadline: Deadline,
    ) -> bool {
        let Some(hash) = record.content_hash else {
            return false;
        };
        let mut bytes = Vec::new();
        let mut limits = ExtractLimits::default();
        limits.timeout = limits.timeout.min(deadline.remaining());
        if record.size > limits.max_input_bytes as u64
            || !read_verified(root, &record, &hash, &mut bytes)
        {
            return false;
        }
        let extractor = extractor_for(language);
        let Ok(extraction) = extractor.extract(&bytes, &limits) else {
            return false;
        };
        let complete = extraction.status == rhumbly_core::ExtractionStatus::Ok;
        let source = Source {
            path: &record.path,
            revision: "worktree",
            bytes: &bytes,
            crlf_checkout: false,
            hash,
        };
        let extractor = extractor.id().as_str();
        let definitions: Vec<_> = extraction
            .symbols
            .into_iter()
            .enumerate()
            .map(|(ordinal, symbol)| {
                extracted_row(&source, extractor, language, complete, ordinal, symbol)
            })
            .collect();
        let room = CALL_CAP - self.calls.len();
        let truncated = extraction.references.len() > room;
        for (ordinal, call) in extraction.references.into_iter().take(room).enumerate() {
            let enclosing = call
                .enclosing
                .and_then(|ordinal| definitions.get(ordinal as usize))
                .cloned();
            self.calls.push(CallReference {
                path: record.path.clone(),
                file_hash: hash,
                extractor: extractor.to_owned(),
                language,
                extraction_id: -1,
                ordinal: ordinal as u32,
                reference: StoredReference {
                    kind: call.kind,
                    receiver: call.receiver,
                    receiver_type: call.receiver_type,
                    receiver_path: call.receiver_path,
                    receiver_class: call.receiver_class,
                    plain_scope: call.plain_scope,
                    import_ordinal: call.import_ordinal,
                    argument_count: call.argument_count.and_then(|count| count.try_into().ok()),
                    name: call.name,
                    qualifier: call.qualifier,
                    enclosing: call.enclosing,
                    range: call.range,
                    name_range: call.name_range,
                },
                enclosing,
            });
        }
        let mut imports_truncated = false;
        if language == Language::Rust {
            let remaining = aliases::IMPORT_CAP.saturating_sub(self.current_imports.len());
            let mut imports = extraction
                .imports
                .into_iter()
                .filter(|import| import.alias.is_some());
            self.current_imports
                .extend(imports.by_ref().take(remaining).map(|import| {
                    rhumbly_store::StoredImport {
                        path: record.path.clone(),
                        file_hash: hash,
                        extractor: extractor.into(),
                        language,
                        target: import.target,
                        alias: import.alias,
                        range: import.range,
                        certainty: rhumbly_core::Certainty::Explicit,
                    }
                }));
            imports_truncated = imports.next().is_some();
        }
        self.replaced.insert(record.path.clone());
        match index {
            Ok(index) => self.files[index] = record,
            Err(index) => self.files.insert(index, record),
        }
        complete && !truncated && !imports_truncated
    }

    pub(crate) fn merge(
        &self,
        scan: &mut ReferenceScan,
        language: Language,
        name: &str,
        fold: bool,
        limit: usize,
    ) {
        scan.sites.retain(|row| !self.replaced.contains(&row.path));
        for call in self.calls.iter().filter(|call| {
            call.language == language
                && (call.reference.name == name
                    || fold && call.reference.name.eq_ignore_ascii_case(name))
        }) {
            if scan.sites.len() >= limit {
                scan.cap_hit = true;
                break;
            }
            scan.sites.push(call.clone());
            scan.examined += 1;
        }
    }
}
