use super::source::Grounder;
use crate::{SearchError, Skipped, deadline::Deadline, symbols::SymbolHit};
use rhumbly_core::{RelativePath, Revision, language_for_path};
use rhumbly_index::{GenerationId, PublishedState, read_published_calls};
use rhumbly_store::{CallSnapshot, StoreError};
use std::{collections::BTreeMap, path::Path, time::Duration};

/// Most definitions read for one file.
pub const FILE_DEFINITION_CAP: usize = 5_000;

/// Grounded definitions of the requested files, read from one pinned generation.
pub struct FileDefinitions {
    /// Pinned generation the definitions belong to.
    pub generation: GenerationId,
    /// Git revision of that generation.
    pub revision: Option<Revision>,
    /// Definitions per requested path in source order, outer definitions before nested ones.
    /// Files without a structural language, or whose bytes changed, have no entry.
    pub files: BTreeMap<RelativePath, Vec<SymbolHit>>,
    /// Files whose definition list stopped at [`FILE_DEFINITION_CAP`].
    pub capped_files: usize,
    /// Files excluded because their bytes could not be verified, and rejected index rows.
    pub skipped: Skipped,
    /// The deadline passed before every file was read.
    pub timed_out: bool,
}

/// Reads the grounded definitions of `paths` in one read transaction, so the context
/// compiler can find the definition enclosing a match without copying index logic.
pub fn file_definitions(
    start: &Path,
    paths: &[RelativePath],
    timeout: Duration,
) -> Result<FileDefinitions, SearchError> {
    let deadline = Deadline::after(timeout);
    let state = read_published_calls(start, timeout, |workspace, snapshot| {
        let mut ground = Grounder::new(
            &workspace.root,
            &snapshot.files,
            snapshot.generation.revision.as_ref(),
        );
        let mut found = FileDefinitions {
            generation: snapshot.generation.id,
            revision: snapshot.generation.revision.clone(),
            files: BTreeMap::new(),
            capped_files: 0,
            skipped: Skipped::default(),
            timed_out: false,
        };
        for path in paths {
            if deadline.expired() {
                found.timed_out = true;
                break;
            }
            read_file(snapshot, &mut ground, path, &mut found)?;
        }
        let stale = ground.files.skipped;
        found.skipped.stale_files += stale.stale_files;
        found.skipped.invalid_index_entries += stale.invalid_index_entries;
        found.skipped.stale_paths = stale.stale_paths;
        Ok(found)
    })?;
    match state {
        PublishedState::Available { snapshot, .. } => Ok(snapshot),
        PublishedState::Unavailable(_) => Err(SearchError::NoPublishedIndex),
        PublishedState::RootMismatch { index_dir, .. } => Err(SearchError::RootMismatch(index_dir)),
    }
}

/// Reads and grounds the definitions of one path. Paths without a structural language have none.
fn read_file(
    snapshot: &CallSnapshot<'_>,
    ground: &mut Grounder<'_>,
    path: &RelativePath,
    found: &mut FileDefinitions,
) -> Result<(), StoreError> {
    let Some(language) = language_for_path(path) else {
        return Ok(());
    };
    let scan = snapshot.file_definitions(path, language, FILE_DEFINITION_CAP)?;
    found.capped_files += usize::from(scan.cap_hit);
    found.skipped.invalid_index_entries += scan.invalid;
    let hits = scan
        .definitions
        .iter()
        .filter_map(|definition| ground.definition(definition))
        .collect();
    found.files.insert(path.clone(), hits);
    Ok(())
}
