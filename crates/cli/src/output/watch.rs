use super::{Output, short_revision};
use rhumbly_core::{ExtractionCounts, RelativePath, Revision};
use rhumbly_index::{GenerationId, WatchEvent};
use serde::Serialize;
use std::io::Write;

impl<W: Write> Output<W> {
    pub(crate) fn watch(&mut self, event: &WatchEvent) -> anyhow::Result<()> {
        let renamed: Vec<_> = event
            .renamed
            .iter()
            .map(|rename| RenameFields {
                from: &rename.from,
                to: &rename.to,
            })
            .collect();
        let compact = compact(event);
        self.emit(
            "rhumbly.watch.v1",
            WatchFields {
                generation: event.generation,
                revision: event.revision.as_ref(),
                revision_changed: event.revision_changed,
                added: &event.added,
                modified: &event.modified,
                deleted: &event.deleted,
                renamed: &renamed,
                added_count: event.added_count,
                modified_count: event.modified_count,
                deleted_count: event.deleted_count,
                renamed_count: event.renamed_count,
                unstable: event.unstable,
                extraction: &event.extraction,
                elapsed_ms: event.elapsed_ms,
                reconcile: event.reconcile.as_str(),
                truncated: &event.truncated,
                semantic_not_updated: true,
            },
            format_args!("{compact}"),
        )
    }
}

fn compact(event: &WatchEvent) -> String {
    format!(
        "watch: generation {}  +{} ~{} -{} ->{}  {}{}  {} ms",
        event.generation,
        event.added_count,
        event.modified_count,
        event.deleted_count,
        event.renamed_count,
        if event.revision_changed {
            "revision changed  "
        } else {
            ""
        },
        short_revision(event.revision.as_ref()),
        event.elapsed_ms,
    )
}

#[derive(Serialize)]
struct WatchFields<'a> {
    generation: GenerationId,
    revision: Option<&'a Revision>,
    revision_changed: bool,
    added: &'a [RelativePath],
    modified: &'a [RelativePath],
    deleted: &'a [RelativePath],
    renamed: &'a [RenameFields<'a>],
    added_count: usize,
    modified_count: usize,
    deleted_count: usize,
    renamed_count: usize,
    unstable: usize,
    #[serde(flatten)]
    extraction: &'a ExtractionCounts,
    elapsed_ms: u128,
    semantic_not_updated: bool,
    reconcile: &'static str,
    truncated: &'a [&'static str],
}

#[derive(Serialize)]
struct RenameFields<'a> {
    from: &'a RelativePath,
    to: &'a RelativePath,
}
