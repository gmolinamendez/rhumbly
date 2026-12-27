use super::{Output, escaped, short_revision};
use rhumbly_core::{RepoId, Revision};
use rhumbly_index::snapshot_import::{CertaintyCounts, RecordCounts, ValidatedSnapshot};
use serde::Serialize;
use std::{collections::BTreeMap, io::Write, path::Path};

impl<W: Write> Output<W> {
    pub(crate) fn snapshot_import(
        &mut self,
        input: &Path,
        snapshot: &ValidatedSnapshot,
    ) -> anyhow::Result<()> {
        let compact = format!(
            "import: valid  repo {}  schema_version {}  generation {}  rev {}  {} files  {} symbols  {} edges  ({} records)",
            escaped(snapshot.header.repo_id.as_str()),
            snapshot.header.schema_version,
            snapshot.header.generation,
            short_revision(snapshot.header.revision.as_ref()),
            snapshot.counts.files,
            snapshot.counts.symbols,
            snapshot.counts.edges,
            snapshot.counts.total,
        );
        let fields = ImportFields {
            input,
            valid: true,
            header: HeaderFields {
                schema_version: snapshot.header.schema_version,
                repo_id: &snapshot.header.repo_id,
                revision: snapshot.header.revision.as_ref(),
                generation: snapshot.header.generation,
                extractor_versions: &snapshot.header.extractor_versions,
            },
            counts: snapshot.counts,
            certainty_counts: snapshot.certainty_counts,
        };
        self.emit("rhumbly.import.v1", fields, format_args!("{compact}"))
    }
}

#[derive(Serialize)]
struct ImportFields<'a> {
    input: &'a Path,
    valid: bool,
    header: HeaderFields<'a>,
    counts: RecordCounts,
    certainty_counts: CertaintyCounts,
}

#[derive(Serialize)]
struct HeaderFields<'a> {
    schema_version: u32,
    repo_id: &'a RepoId,
    revision: Option<&'a Revision>,
    generation: u64,
    extractor_versions: &'a BTreeMap<String, String>,
}
