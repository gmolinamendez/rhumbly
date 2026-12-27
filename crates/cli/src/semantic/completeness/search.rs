//! Searches the current files for the old name, with and without proposed edits.

use super::{
    names::{LanguageGroup, Needle},
    uses::{PossibleUses, Span},
};
use rhumbly_core::{Language, RelativePath};
use rhumbly_workspace::{
    WalkLimits, WalkOutcome, Workspace, in_sibling_worktree, is_sibling_worktree,
    open_regular_file, walk_pruned,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::Read,
    time::{Duration, Instant},
};

const MAX_CHECK_TIME: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Mentions {
    /// Files without any edit that contain the name.
    pub files: Vec<RelativePath>,
    pub uses: PossibleUses,
    pub unchecked: usize,
}

/// The proposed edits of one file and the content that they belong to.
struct Edited<'a> {
    hash: Option<&'a str>,
    spans: Vec<Span>,
}

fn edited_files(preview: &Value) -> BTreeMap<&str, Edited<'_>> {
    let mut files = BTreeMap::<_, Edited>::new();
    for edit in preview["edits"].as_array().into_iter().flatten() {
        let Some(path) = edit["path"].as_str() else {
            continue;
        };
        let file = files.entry(path).or_insert_with(|| Edited {
            hash: edit["file_hash"].as_str(),
            spans: Vec::new(),
        });
        let offset = |end: &str| {
            edit["byte_range"][end]
                .as_u64()
                .and_then(|offset| usize::try_from(offset).ok())
        };
        if let (Some(start), Some(end)) = (offset("start"), offset("end")) {
            file.spans.push(Span { start, end });
        }
    }
    for file in files.values_mut() {
        file.spans.sort_unstable();
    }
    files
}

/// Searches the files of the queried file's languages for uses that the preview leaves alone.
pub(super) fn mentions(
    workspace: &Workspace,
    queried: &RelativePath,
    needle: &Needle,
    preview: &Value,
) -> Mentions {
    let mut mentions = Mentions::default();
    if Language::for_path(queried).is_none() {
        // Which other files could use the name is unknown.
        mentions.unchecked = 1;
        return mentions;
    }
    let limits = WalkLimits::default();
    let Some(walked) = walk(workspace, queried, &limits) else {
        mentions.unchecked = 1;
        return mentions;
    };
    mentions.unchecked = walked.skipped.unreadable + walked.skipped.too_deep;
    if !walked.files.iter().any(|file| file.path == *queried) {
        // The folder of the queried file is ignored, so its neighbours were not searched.
        mentions.unchecked += 1;
    }
    let edited = edited_files(preview);
    let group = LanguageGroup::of(queried);
    let deadline = Instant::now() + MAX_CHECK_TIME;
    let mut bytes = Vec::new();
    for file in walked.files {
        if !group.covers(&file.path) {
            continue;
        }
        let read = !file.oversized
            && Instant::now() < deadline
            && read_file(workspace, &file.path, &limits, &mut bytes);
        let edits = edited.get(file.path.as_str());
        // Edit ranges say nothing about a file that changed since the preview.
        let changed =
            edits.is_some_and(|edits| edits.hash != Some(blake3::hash(&bytes).to_hex().as_str()));
        // A NUL byte means UTF-16 or binary content, which this search cannot read.
        if !read || changed || bytes.contains(&0) {
            mentions.unchecked += 1;
            continue;
        }
        let spans = edits.map_or(&[][..], |edits| edits.spans.as_slice());
        let found = mentions.uses.add_file(&file.path, &bytes, needle, spans);
        if found && edits.is_none() {
            mentions.files.push(file.path);
        }
    }
    mentions
}

/// The files in the workspace scope, without the copies that other worktrees hold.
fn walk(workspace: &Workspace, queried: &RelativePath, limits: &WalkLimits) -> Option<WalkOutcome> {
    let root = workspace.root.clone();
    let skip_copies = !in_sibling_worktree(&root, queried);
    walk_pruned(workspace, limits, move |folder| {
        skip_copies && is_sibling_worktree(&root, &root.join(folder.as_str()))
    })
    .ok()
}

/// Replaces `bytes` with the content of the file, and says whether that worked.
fn read_file(
    workspace: &Workspace,
    path: &RelativePath,
    limits: &WalkLimits,
    bytes: &mut Vec<u8>,
) -> bool {
    bytes.clear();
    open_regular_file(&workspace.root, path)
        .ok()
        .flatten()
        .is_some_and(|open| open.take(limits.max_file_bytes).read_to_end(bytes).is_ok())
}
