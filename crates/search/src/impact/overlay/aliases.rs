use super::{CallSnapshot, Deadline, ImpactReport, Overlay, RelativePath};
use rhumbly_core::{ContentHash, Language, ReceiverKind};
use rhumbly_store::{CallReference, StoreError, StoredImport};

pub(super) const IMPORT_CAP: usize = 8_192;

pub(crate) struct ImportAlias {
    pub(crate) spelling: String,
    source: RelativePath,
    hash: ContentHash,
}

impl ImportAlias {
    pub(crate) fn matches(&self, row: &CallReference) -> bool {
        row.path == self.source
            && row.file_hash == self.hash
            && row.reference.receiver == ReceiverKind::None
    }
}

impl Overlay {
    pub(super) fn collect_aliases(
        &mut self,
        snapshot: &CallSnapshot<'_>,
        deadline: Deadline,
        report: &mut ImpactReport,
    ) {
        if !report
            .changed_symbols
            .iter()
            .any(|symbol| symbol.definition.language == "rust")
        {
            return;
        }
        for import in std::mem::take(&mut self.current_imports) {
            self.add_alias(import);
        }
        let mut seen = 0;
        let result = snapshot.visit_imports::<StoreError>(IMPORT_CAP + 1, |import| {
            seen += 1;
            if seen > IMPORT_CAP || deadline.expired() {
                return Ok(false);
            }
            if !self.replaced.contains(&import.path) {
                self.add_alias(import);
            }
            Ok(true)
        });
        if seen > IMPORT_CAP || deadline.expired() || result.is_err() {
            report.truncate("import_aliases_incomplete");
        }
    }

    fn add_alias(&mut self, import: StoredImport) {
        if import.language != Language::Rust {
            return;
        }
        let Some((_, name)) = import.target.rsplit_once("::") else {
            return;
        };
        let Some(spelling) = import.alias.filter(|alias| alias != name) else {
            return;
        };
        let Some(path) = rhumbly_graph::rust_import_file(&import.path, &import.target, &self.files)
        else {
            return;
        };
        self.aliases
            .entry((path, name.to_owned()))
            .or_default()
            .push(ImportAlias {
                spelling,
                source: import.path,
                hash: import.file_hash,
            });
    }

    pub(crate) fn aliases(&self, path: &RelativePath, name: &str) -> &[ImportAlias] {
        self.aliases
            .get(&(path.clone(), name.to_owned()))
            .map_or(&[], Vec::as_slice)
    }
}
