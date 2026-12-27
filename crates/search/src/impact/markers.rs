use super::ImpactReport;
use crate::{deadline::Deadline, read_verified, symbols::SymbolHit};
use rhumbly_adapters::{ExtractLimits, TestMarkers};
use rhumbly_core::{Freshness, Language, RelativePath, language_for_path};
use rhumbly_store::FileRecord;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Whether `path` follows a repository test-file naming or directory convention.
pub fn test_path(path: &RelativePath) -> bool {
    let (dirs, file) = path
        .as_str()
        .rsplit_once('/')
        .unwrap_or(("", path.as_str()));
    dirs.split('/')
        .any(|dir| matches!(dir, "test" | "tests") || dir.ends_with("Tests"))
        || file.ends_with("Test.php")
        || file.ends_with("_test.rs")
        || file.ends_with("_test.go")
        || match language_for_path(path) {
            Some(Language::TypeScript | Language::JavaScript) => file
                .rsplit_once('.')
                .is_some_and(|(stem, _)| stem.ends_with(".test") || stem.ends_with(".spec")),
            Some(Language::Python) if file.ends_with(".py") => {
                file.starts_with("test_") || file.ends_with("_test.py")
            }
            _ => false,
        }
}

/// Reads each candidate file once, retaining only marker results after the hash check.
pub(super) struct MarkerCache<'a> {
    root: &'a Path,
    files: &'a [FileRecord],
    deadline: Deadline,
    matches: BTreeMap<RelativePath, BTreeSet<u64>>,
    candidates: BTreeMap<RelativePath, Vec<&'a SymbolHit>>,
}

impl<'a> MarkerCache<'a> {
    pub(super) fn new(root: &'a Path, files: &'a [FileRecord], deadline: Deadline) -> Self {
        Self {
            root,
            files,
            deadline,
            matches: BTreeMap::new(),
            candidates: BTreeMap::new(),
        }
    }

    pub(super) fn register(&mut self, hit: &'a SymbolHit) {
        if hit.language == Language::Go && !hit.path.as_str().ends_with("_test.go") {
            return;
        }
        self.candidates
            .entry(hit.path.clone())
            .or_default()
            .push(hit);
    }

    pub(super) fn marked(&mut self, hit: &SymbolHit, report: &mut ImpactReport) -> bool {
        if let Some(candidates) = self.candidates.remove(&hit.path) {
            let marked = self.read(hit, candidates, report);
            self.matches.insert(hit.path.clone(), marked);
        }
        self.matches
            .get(&hit.path)
            .is_some_and(|starts| starts.contains(&hit.byte_range.start()))
    }

    fn read(
        &self,
        hit: &SymbolHit,
        candidates: Vec<&SymbolHit>,
        report: &mut ImpactReport,
    ) -> BTreeSet<u64> {
        let mut bytes = Vec::new();
        let file = self
            .files
            .binary_search_by(|file| file.path.cmp(&hit.path))
            .ok()
            .and_then(|index| self.files.get(index));
        if !file.is_some_and(|file| {
            read_verified(self.root, file, &hit.provenance.file_hash, &mut bytes)
        }) {
            report.note("stale_index");
            report.freshness = Freshness::Stale;
            return BTreeSet::new();
        }
        let mut limits = ExtractLimits::default();
        limits.timeout = limits.timeout.min(self.deadline.remaining());
        let Ok(markers) = TestMarkers::parse(hit.language, &bytes, &limits) else {
            report.truncate("test_markers_unavailable");
            return BTreeSet::new();
        };
        candidates
            .into_iter()
            .take_while(|_| !self.deadline.expired())
            .filter_map(|hit| {
                markers
                    .has(hit.byte_range)
                    .then_some(hit.byte_range.start())
            })
            .collect()
    }
}
