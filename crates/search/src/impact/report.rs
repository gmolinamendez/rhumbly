use super::{AffectedContract, ContractChange, ImpactError, TestRecommendation, recommendation};
use rhumbly_core::{
    ByteRange, Certainty, ContentHash, Freshness, RelativePath, Revision, SymbolKind,
};
use serde::Serialize;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

pub const SCHEMA: &str = "rhumbly.impact.v2";
/// A comparison of every tracked file found no change.
pub const NO_CHANGES: &str = "no_changes";
/// No compared file changed, but symlinks or some tracked files were not compared.
pub const FILES_NOT_COMPARED: &str = "files_not_compared";

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Added,
    Modified,
    Deleted,
    Unreadable,
    Unsupported,
}

impl Change {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Unreadable => "unreadable",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct Range {
    pub start: u64,
    pub end: u64,
}

impl From<ByteRange> for Range {
    fn from(value: ByteRange) -> Self {
        Self {
            start: value.start(),
            end: value.end(),
        }
    }
}

#[derive(Clone, Serialize)]
pub struct Evidence {
    pub revision: String,
    pub file_hash: String,
    pub byte_range: Range,
    pub extractor: String,
    pub certainty: Certainty,
}

impl Evidence {
    pub(super) fn new(
        revision: &str,
        hash: ContentHash,
        range: ByteRange,
        extractor: &str,
    ) -> Self {
        Self {
            revision: revision.to_owned(),
            file_hash: hash.to_string(),
            byte_range: range.into(),
            extractor: extractor.to_owned(),
            certainty: Certainty::Explicit,
        }
    }
}

#[derive(Serialize)]
pub struct Hunk {
    pub before: Range,
    pub after: Range,
}

#[derive(Serialize)]
pub struct FileChange {
    pub path: RelativePath,
    pub kind: Change,
    pub before: Option<Evidence>,
    pub after: Option<Evidence>,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
}

#[derive(Clone, Serialize)]
pub struct Definition {
    pub path: RelativePath,
    pub name: String,
    pub qualified_name: String,
    pub symbol_kind: SymbolKind,
    pub language: &'static str,
    pub provenance: Evidence,
}

#[derive(Clone, Serialize)]
pub struct SymbolChange {
    pub kind: Change,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract_change: Option<ContractChange>,
    #[serde(flatten)]
    pub definition: Definition,
    pub context: Option<Definition>,
}

#[derive(Clone, Serialize)]
pub struct Link {
    pub path: RelativePath,
    pub name: String,
    pub caller: Option<Definition>,
    pub target: Definition,
    pub site: Evidence,
    pub certainty: Certainty,
    pub resolver: Cow<'static, str>,
}

#[derive(Clone, Serialize)]
pub struct ImpactPath {
    pub changed_symbol: SymbolChange,
    pub links: Vec<Link>,
    pub certainty: Certainty,
}

#[derive(Clone, Serialize)]
pub struct Dependent {
    pub key: usize,
    pub path: RelativePath,
    pub name: String,
    pub provenance: Evidence,
    pub certainty: Certainty,
    pub impact_paths: Vec<ImpactPath>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestReason {
    Marker,
    Path,
}

#[derive(Serialize)]
pub struct ImpactTest {
    pub dependent_key: usize,
    pub reason: TestReason,
}

/// A symbol whose declared value type names a changed type. The match is a plain name, so the
/// certainty stays [`Certainty::Candidate`].
#[derive(Serialize)]
pub struct TypeUsage {
    pub path: RelativePath,
    pub name: String,
    pub qualified_name: String,
    pub symbol_kind: SymbolKind,
    pub value_type: String,
    pub provenance: Evidence,
    pub certainty: Certainty,
    pub changed_type: String,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Uncertainty {
    pub reason: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<&'static str>,
}

#[derive(Serialize)]
pub struct ImpactReport {
    pub schema: &'static str,
    pub base_revision: Revision,
    pub generation: Option<String>,
    pub freshness: Freshness,
    pub changed_files: Vec<FileChange>,
    pub changed_symbols: Vec<SymbolChange>,
    pub affected_contracts: Vec<AffectedContract>,
    pub test_recommendation: TestRecommendation,
    pub dependents: Vec<Dependent>,
    pub tests: Vec<ImpactTest>,
    pub type_usages: Vec<TypeUsage>,
    pub uncertainty: BTreeSet<Uncertainty>,
    #[serde(skip)]
    used: usize,
    #[serde(skip)]
    budget: usize,
    /// File comparison stopped before every in-scope path was classified.
    #[serde(skip)]
    file_set_partial: bool,
    /// Files exist that the comparison should cover and does not.
    #[serde(skip)]
    uncompared: bool,
}

impl ImpactReport {
    pub(super) fn new(base_revision: Revision, budget: usize) -> Result<Self, ImpactError> {
        let mut report = Self {
            schema: SCHEMA,
            base_revision,
            generation: None,
            freshness: Freshness::Unavailable,
            changed_files: Vec::new(),
            changed_symbols: Vec::new(),
            affected_contracts: Vec::new(),
            test_recommendation: TestRecommendation::new(),
            dependents: Vec::new(),
            tests: Vec::new(),
            type_usages: Vec::new(),
            uncertainty: BTreeSet::new(),
            used: 0,
            budget,
            file_set_partial: false,
            uncompared: false,
        };
        report.used = serde_json::to_vec(&report)?.len() + 1;
        Ok(report)
    }

    pub(super) fn mark_file_set_partial(&mut self) {
        self.file_set_partial = true;
    }

    /// A symlink, submodule, or tracked file that is ignored or secret was not compared.
    pub(super) fn mark_uncompared(&mut self) {
        self.uncompared = true;
    }

    /// Why a finished working-tree comparison reports no changed file, or `None` when it found
    /// one or stopped early. Index coverage does not matter: it is independent of file equality.
    pub(super) fn unchanged_reason(&self) -> Option<&'static str> {
        if !self.changed_files.is_empty()
            || self.file_set_partial
            || file_set_incomplete(&self.uncertainty)
        {
            return None;
        }
        Some(if self.uncompared {
            FILES_NOT_COMPARED
        } else {
            NO_CHANGES
        })
    }

    pub(super) fn note(&mut self, reason: &'static str) {
        self.uncertainty.insert(Uncertainty {
            reason,
            detail: None,
        });
    }

    pub(super) fn truncate(&mut self, detail: &'static str) {
        self.uncertainty.insert(Uncertainty {
            reason: "truncated",
            detail: Some(detail),
        });
    }

    pub(super) fn file(&mut self, value: FileChange) -> Result<bool, ImpactError> {
        if !self.charge(&value)? {
            return Ok(false);
        }
        self.changed_files.push(value);
        Ok(true)
    }

    pub(super) fn symbol(&mut self, value: SymbolChange) -> Result<bool, ImpactError> {
        if let Some(kind) = value
            .contract_change
            .filter(|kind| *kind != ContractChange::BodyOnly)
        {
            let contract = AffectedContract::new(&value.definition, kind, value.kind);
            self.test_recommendation
                .require_full_suite(if kind == ContractChange::ContractAdded {
                    "contract_added"
                } else {
                    "contract_breaking_change"
                });
            if self.charge(&contract)? {
                self.affected_contracts.push(contract);
            }
        }
        if !self.charge(&value)? {
            return Ok(false);
        }
        self.changed_symbols.push(value);
        Ok(true)
    }

    pub(super) fn usage(&mut self, value: TypeUsage) -> Result<bool, ImpactError> {
        if !self.charge(&value)? {
            return Ok(false);
        }
        self.type_usages.push(value);
        Ok(true)
    }

    pub(super) fn dependent(&mut self, mut value: Dependent, reason: Option<TestReason>) {
        value.key = self.dependents.len();
        if let Some(reason) = reason {
            self.tests.push(ImpactTest {
                dependent_key: value.key,
                reason,
            });
        }
        self.dependents.push(value);
    }

    fn charge(&mut self, item: &impl Serialize) -> Result<bool, ImpactError> {
        let cost = serde_json::to_vec(item)?.len() + 1;
        if self.used + cost > self.budget {
            self.truncate("budget");
            return Ok(false);
        }
        self.used += cost;
        Ok(true)
    }

    pub(super) fn finish(mut self) -> Result<Self, ImpactError> {
        let paths_before = added_or_deleted(&self.changed_files);
        loop {
            let dropped_path = added_or_deleted(&self.changed_files) != paths_before;
            self.note_rename_gaps(dropped_path);
            recommendation::update(&mut self);
            if self.serialized_bytes()? <= self.budget {
                return Ok(self);
            }
            self.fit_budget()?;
        }
    }

    fn note_rename_gaps(&mut self, dropped_path: bool) {
        if rename_gap(
            &self.changed_files,
            dropped_path || self.file_set_partial || file_set_incomplete(&self.uncertainty),
        ) {
            self.note("renames_not_detected");
        }
    }

    fn fit_budget(&mut self) -> Result<(), ImpactError> {
        self.truncate("budget");
        recommendation::update(self);
        let mut remaining = self.serialized_bytes()?;
        let test_keys: BTreeSet<_> = self.tests.iter().map(|test| test.dependent_key).collect();
        for index in (0..self.dependents.len()).rev() {
            if remaining <= self.budget {
                break;
            }
            if !test_keys.contains(&self.dependents[index].key) {
                remaining -= remove_cost(&mut self.dependents, index)?;
            }
        }
        while remaining > self.budget {
            remaining -= self.drop_last()?;
        }
        Ok(())
    }

    fn serialized_bytes(&self) -> Result<usize, serde_json::Error> {
        Ok(serde_json::to_vec(self)?.len() + 1)
    }

    fn drop_last(&mut self) -> Result<usize, ImpactError> {
        if let Some(index) = self.dependents.len().checked_sub(1) {
            let key = self.dependents[index].key;
            let mut removed = remove_cost(&mut self.dependents, index)?;
            if let Some(index) = self.tests.len().checked_sub(1)
                && self.tests[index].dependent_key == key
            {
                removed += remove_cost(&mut self.tests, index)?;
            }
            return Ok(removed);
        }
        if let Some(index) = self.type_usages.len().checked_sub(1) {
            return Ok(remove_cost(&mut self.type_usages, index)?);
        }
        if let Some(index) = self.changed_symbols.len().checked_sub(1) {
            return Ok(remove_cost(&mut self.changed_symbols, index)?);
        }
        if let Some(index) = self.affected_contracts.len().checked_sub(1) {
            return Ok(remove_cost(&mut self.affected_contracts, index)?);
        }
        let index = self
            .changed_files
            .len()
            .checked_sub(1)
            .ok_or(ImpactError::BudgetTooSmall(self.budget))?;
        Ok(remove_cost(&mut self.changed_files, index)?)
    }
}

fn remove_cost<T: Serialize>(
    values: &mut Vec<T>,
    index: usize,
) -> Result<usize, serde_json::Error> {
    let data = serde_json::to_vec(&values.remove(index))?;
    Ok(data.len() + usize::from(!values.is_empty()))
}

fn added_or_deleted(files: &[FileChange]) -> usize {
    files
        .iter()
        .filter(|file| matches!(file.kind, Change::Added | Change::Deleted))
        .count()
}

/// A same-hash rename is the deleted path and the added path that share one content hash.
/// The pair cannot be reported when the file set is incomplete, a hash is ambiguous, a path
/// has no hash while the other side still has a candidate, or two unreadable paths remain.
fn rename_gap(files: &[FileChange], incomplete: bool) -> bool {
    if incomplete {
        return true;
    }
    let mut added = BTreeMap::<&str, u32>::new();
    let mut deleted = BTreeMap::<&str, u32>::new();
    let mut added_unhashed = false;
    let mut deleted_unhashed = false;
    let mut added_any = false;
    let mut deleted_any = false;
    let mut opaque = 0u32;
    for file in files {
        match file.kind {
            Change::Added => {
                added_any = true;
                count_hash(file.after.as_ref(), &mut added, &mut added_unhashed);
            }
            Change::Deleted => {
                deleted_any = true;
                count_hash(file.before.as_ref(), &mut deleted, &mut deleted_unhashed);
            }
            Change::Unreadable | Change::Unsupported => opaque += 1,
            Change::Modified => {}
        }
    }
    if (added_unhashed && deleted_any) || (deleted_unhashed && added_any) {
        return true;
    }
    if opaque > 0 && (added_any || deleted_any || opaque > 1) {
        return true;
    }
    added.iter().any(|(hash, &count)| {
        deleted
            .get(hash)
            .is_some_and(|&other| count != 1 || other != 1)
    })
}

fn count_hash<'a>(
    evidence: Option<&'a Evidence>,
    counts: &mut BTreeMap<&'a str, u32>,
    unhashed: &mut bool,
) {
    match evidence {
        Some(evidence) => *counts.entry(evidence.file_hash.as_str()).or_default() += 1,
        None => *unhashed = true,
    }
}

fn file_set_incomplete(uncertainty: &BTreeSet<Uncertainty>) -> bool {
    uncertainty
        .iter()
        .any(|item| item.reason == "truncated" && item.detail.is_some_and(incomplete_file_detail))
}

fn incomplete_file_detail(detail: &str) -> bool {
    matches!(
        detail,
        "base_path_bytes"
            | "base_path_length"
            | "base_tree_size"
            | "changed_files_limit"
            | "duplicate_tree_entry"
            | "file_size"
            | "incomplete_walk"
            | "invalid_base_tree"
            | "total_read_bytes"
            | "unsupported_path"
            | "walk_depth"
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::{Change, FileChange, ImpactReport, Uncertainty, rename_gap};
    use rhumbly_core::{ByteRange, ContentHash, RelativePath, Revision};

    fn hashed(kind: Change, name: &str, hash_byte: u8) -> FileChange {
        let evidence = super::Evidence::new(
            "rev",
            ContentHash::new([hash_byte; 32]),
            ByteRange::new(0, 1).expect("range"),
            "rhumbly.git-blob/1",
        );
        let (before, after) = match kind {
            Change::Deleted => (Some(evidence), None),
            Change::Added => (None, Some(evidence)),
            Change::Modified | Change::Unreadable | Change::Unsupported => (None, None),
        };
        FileChange {
            path: RelativePath::new(name).expect("path"),
            kind,
            before,
            after,
            binary: false,
            hunks: Vec::new(),
        }
    }

    fn unhashed(kind: Change, name: &str) -> FileChange {
        FileChange {
            path: RelativePath::new(name).expect("path"),
            kind,
            before: None,
            after: None,
            binary: false,
            hunks: Vec::new(),
        }
    }

    fn empty_report() -> ImpactReport {
        ImpactReport::new(Revision::new("a".repeat(40)).expect("revision"), 1_000_000)
            .expect("report")
    }

    fn has_rename_note(report: &ImpactReport) -> bool {
        report
            .uncertainty
            .iter()
            .any(|item| item.reason == "renames_not_detected")
    }

    #[test]
    fn unchanged_reason_requires_a_finished_comparison_of_every_tracked_file() {
        let mut report = empty_report();
        report.truncate("partial_index_coverage");
        assert_eq!(report.unchanged_reason(), Some(super::NO_CHANGES));

        report.mark_uncompared();
        assert_eq!(report.unchanged_reason(), Some(super::FILES_NOT_COMPARED));

        let mut truncated = empty_report();
        truncated.truncate("file_size");
        assert_eq!(truncated.unchanged_reason(), None);

        let mut interrupted = empty_report();
        interrupted.mark_file_set_partial();
        assert_eq!(interrupted.unchanged_reason(), None);
    }

    #[test]
    fn a_unique_same_hash_pair_is_not_a_gap() {
        let files = [
            hashed(Change::Deleted, "old.rs", 1),
            hashed(Change::Added, "new.rs", 1),
            hashed(Change::Added, "other.rs", 2),
        ];
        assert!(!rename_gap(&files, false));
    }

    #[test]
    fn an_ambiguous_hash_or_a_missing_hash_is_a_gap() {
        let ambiguous = [
            hashed(Change::Deleted, "old.rs", 1),
            hashed(Change::Added, "a.rs", 1),
            hashed(Change::Added, "b.rs", 1),
        ];
        assert!(rename_gap(&ambiguous, false));
        let missing = [
            unhashed(Change::Deleted, "old.rs"),
            hashed(Change::Added, "new.rs", 1),
        ];
        assert!(rename_gap(&missing, false));
        assert!(!rename_gap(&[unhashed(Change::Deleted, "old.rs")], false));
        assert!(rename_gap(
            &[
                unhashed(Change::Unreadable, "old.rs"),
                hashed(Change::Added, "new.rs", 1),
            ],
            false
        ));
        assert!(!rename_gap(
            &[unhashed(Change::Unreadable, "old.rs")],
            false
        ));
        assert!(rename_gap(&[hashed(Change::Deleted, "old.rs", 1)], true));
    }

    #[test]
    fn different_content_is_not_a_same_hash_pair() {
        let files = [
            hashed(Change::Deleted, "old.rs", 1),
            hashed(Change::Added, "new.rs", 2),
        ];
        assert!(!rename_gap(&files, false));
    }

    #[test]
    fn finish_omits_the_note_for_a_unique_pair_and_keeps_it_when_a_side_is_dropped() {
        let mut report = empty_report();
        report
            .changed_files
            .push(hashed(Change::Deleted, "old.rs", 1));
        report
            .changed_files
            .push(hashed(Change::Added, "new.rs", 1));
        let finished = report.finish().expect("finish");
        assert!(!has_rename_note(&finished));

        let mut tight = empty_report();
        tight
            .changed_files
            .push(hashed(Change::Deleted, "old.rs", 1));
        tight.changed_files.push(hashed(Change::Added, "new.rs", 1));
        tight.budget = serde_json::to_vec(&tight).expect("size").len();
        let finished = tight.finish().expect("finish");
        assert!(has_rename_note(&finished));
        assert!(finished.uncertainty.iter().any(|item| {
            item == &Uncertainty {
                reason: "truncated",
                detail: Some("budget"),
            }
        }));
    }

    #[test]
    fn a_caller_timeout_keeps_a_reported_same_hash_pair() {
        let mut report = empty_report();
        report.truncate("query_timeout");
        report
            .changed_files
            .push(hashed(Change::Deleted, "old.rs", 1));
        report
            .changed_files
            .push(hashed(Change::Added, "new.rs", 1));
        let finished = report.finish().expect("finish");
        assert!(!has_rename_note(&finished));

        let mut stopped = empty_report();
        stopped.mark_file_set_partial();
        stopped
            .changed_files
            .push(hashed(Change::Deleted, "old.rs", 1));
        stopped
            .changed_files
            .push(hashed(Change::Added, "new.rs", 1));
        let finished = stopped.finish().expect("finish");
        assert!(has_rename_note(&finished));
    }

    #[test]
    fn an_incomplete_file_set_keeps_the_note_for_a_unique_pair() {
        let mut report = empty_report();
        report.uncertainty.insert(Uncertainty {
            reason: "truncated",
            detail: Some("changed_files_limit"),
        });
        report
            .changed_files
            .push(hashed(Change::Deleted, "old.rs", 1));
        report
            .changed_files
            .push(hashed(Change::Added, "new.rs", 1));
        let finished = report.finish().expect("finish");
        assert!(has_rename_note(&finished));
    }
}
