use super::{FactKind, GroundedFact};
use crate::{CoverageReason, coverage_reason::note, deadline::Deadline, read_verified};
use rhumbly_adapters::cross_repo::{CrossRepoLimits, extract};
use rhumbly_core::Revision;
use rhumbly_index::FileRecord;
use std::path::Path;

pub(super) const MAX_MANIFESTS: usize = 4096;
const MAX_SCAN_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Scan {
    pub reasons: Vec<CoverageReason>,
    pub facts: Vec<GroundedFact>,
    pub stale_files: usize,
    pub skipped_files: usize,
    pub incomplete: bool,
    pub unverified: bool,
    pub truncated: bool,
}

pub(super) fn collect(
    root: &Path,
    files: &[FileRecord],
    revision: Option<&Revision>,
    deadline: Deadline,
) -> Scan {
    let mut scan = Scan::default();
    let mut buffer = Vec::new();
    let mut limits = CrossRepoLimits::default();
    let mut bytes_left = MAX_SCAN_BYTES;
    for (index, file) in files.iter().enumerate() {
        if deadline.expired() || index == MAX_MANIFESTS {
            let reason = if deadline.expired() {
                "deadline"
            } else {
                "lookup cap"
            };
            note(&mut scan.reasons, reason, Some(&file.path));
            scan.incomplete = true;
            break;
        }
        if file.size > limits.max_input_bytes as u64 {
            note(
                &mut scan.reasons,
                "unreadable or oversized file",
                Some(&file.path),
            );
            scan.skipped_files += 1;
            scan.unverified = true;
            continue;
        }
        if file.size > bytes_left {
            note(&mut scan.reasons, "extraction limit", Some(&file.path));
            scan.incomplete = true;
            break;
        }
        bytes_left -= file.size;
        limits.timeout = deadline.remaining();
        scan.file(root, file, revision, &limits, &mut buffer);
        let new_facts = scan
            .facts
            .iter()
            .rev()
            .take_while(|fact| fact.path == file.path);
        for fact in new_facts {
            match fact.fact.kind {
                FactKind::Identity | FactKind::Service | FactKind::Locked => {
                    limits.max_packages = limits.max_packages.saturating_sub(1);
                }
                _ => {
                    limits.max_dependencies = limits.max_dependencies.saturating_sub(1);
                }
            }
        }
    }
    if deadline.expired() {
        note(&mut scan.reasons, "deadline", None);
        scan.incomplete = true;
    }
    scan
}

impl Scan {
    fn file(
        &mut self,
        root: &Path,
        file: &FileRecord,
        revision: Option<&Revision>,
        limits: &CrossRepoLimits,
        buffer: &mut Vec<u8>,
    ) {
        let Some(hash) = file.content_hash else {
            note(
                &mut self.reasons,
                "unreadable or oversized file",
                Some(&file.path),
            );
            self.skipped_files += 1;
            self.unverified = true;
            return;
        };
        if !read_verified(root, file, &hash, buffer) {
            note(&mut self.reasons, "stale", Some(&file.path));
            self.stale_files += 1;
            return;
        }
        let Ok(extraction) = extract(file.path.as_str(), buffer, limits) else {
            note(&mut self.reasons, "unreadable manifest", Some(&file.path));
            self.skipped_files += 1;
            return;
        };
        if extraction.truncated {
            note(&mut self.reasons, "extraction limit", Some(&file.path));
            self.truncated = true;
        }
        let newlines: Vec<_> = buffer
            .iter()
            .enumerate()
            .filter_map(|(offset, &byte)| (byte == b'\n').then_some(offset as u64))
            .collect();
        self.facts
            .extend(extraction.facts.into_iter().map(|fact| GroundedFact {
                path: file.path.clone(),
                revision: revision.cloned(),
                file_hash: hash,
                line: newlines.partition_point(|&offset| offset < fact.byte_range.start()) + 1,
                target: None,
                resolved_version: None,
                resolved_from: None,
                resolution_certainty: None,
                fact,
            }));
    }
}
