//! Evidence that a rename preview may leave uses of the old name behind.
//!
//! A server can answer before its project is loaded, or for a file outside every project, and
//! its short answer looks like a complete one. The current files on disk are the second source.

mod conflict;
mod names;

use crate::output::escaped;
use names::{LanguageGroup, contains_name, identifier_at};
use rhumbly_core::{Language, RelativePath};
use rhumbly_workspace::{
    WalkLimits, Workspace, in_sibling_worktree, is_sibling_worktree, open_regular_file, walk_pruned,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    io::Read,
    time::{Duration, Instant},
};

const MAX_EXAMPLES: usize = 5;
const MAX_CHECK_TIME: Duration = Duration::from_secs(10);

/// What the preview's completeness check covers and found.
#[derive(Serialize)]
struct Completeness {
    status: &'static str,
    reasons: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    conflict: Option<conflict::Conflict>,
    /// Files without any edit that contain the old name as a whole identifier.
    other_files: usize,
    examples: Vec<RelativePath>,
    /// Files that could not be read for the check.
    unchecked_files: usize,
}

#[derive(Default)]
struct Mentions {
    files: Vec<RelativePath>,
    unchecked: usize,
}

/// Replaces the server's load state in a rename result with a `completeness` report.
pub(super) fn describe(
    result: &mut Value,
    workspace: &Workspace,
    path: &RelativePath,
    source: &str,
    offset: usize,
    new_name: &str,
) -> anyhow::Result<()> {
    let loaded = result
        .as_object_mut()
        .and_then(|fields| fields.remove("project_loaded"));
    if result["preview"].is_null() {
        return Ok(());
    }
    let group = LanguageGroup::of(path);
    let name = identifier_at(source, offset, group);
    let mentions = name.map_or_else(Mentions::default, |name| {
        mentions_without_edit(workspace, path, name, &result["preview"])
    });
    // An older daemon sends no load state for these languages, which is unknown as well.
    let loading_unknown = match loaded {
        Some(loaded) => loaded != true,
        None => group == LanguageGroup::Script,
    };
    let preview = &result["preview"];
    let left_out = preview["rejected_targets"].as_u64() > Some(0)
        || preview["unsupported_operations"]
            .as_array()
            .is_some_and(|operations| !operations.is_empty());
    let conflict = conflict::find(workspace, path, &result["preview"], new_name);
    let reasons: Vec<_> = [
        (conflict.is_some(), "new_name_taken"),
        (loading_unknown, "project_load_unconfirmed"),
        (name.is_none(), "name_unknown"),
        (!mentions.files.is_empty(), "name_in_other_files"),
        (mentions.unchecked > 0, "files_not_checked"),
        (preview["truncated"] == true, "preview_truncated"),
        (left_out, "changes_left_out"),
    ]
    .into_iter()
    .filter_map(|(applies, reason)| applies.then_some(reason))
    .collect();
    result["completeness"] = serde_json::to_value(Completeness {
        status: if reasons.is_empty() {
            "no_gaps_found"
        } else {
            "unconfirmed"
        },
        reasons,
        conflict,
        other_files: mentions.files.len(),
        examples: mentions.files.into_iter().take(MAX_EXAMPLES).collect(),
        unchecked_files: mentions.unchecked,
    })?;
    Ok(())
}

/// The warning line of a compact preview, empty when nothing suggests missing edits.
pub(super) fn warning(completeness: &Value, queried: &str) -> String {
    let reasons: Vec<_> = completeness["reasons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|reason| *reason != "new_name_taken")
        .map(|reason| describe_reason(reason, completeness))
        .collect();
    let mut warning = conflict::warning(&completeness["conflict"], queried);
    if !reasons.is_empty() {
        warning.push_str(&format!("may be incomplete: {}\n", reasons.join("; ")));
    }
    warning
}

fn describe_reason(reason: &str, completeness: &Value) -> String {
    match reason {
        "project_load_unconfirmed" => {
            "the server did not confirm that it loaded the project".to_owned()
        }
        "name_unknown" => "no name at this position to look for in other files".to_owned(),
        "name_in_other_files" => describe_files(completeness),
        "files_not_checked" => format!(
            "{} files or folders not searched",
            completeness["unchecked_files"]
        ),
        "preview_truncated" => "preview truncated".to_owned(),
        "changes_left_out" => "some proposed changes were left out".to_owned(),
        other => other.to_owned(),
    }
}

fn describe_files(completeness: &Value) -> String {
    let count = completeness["other_files"].as_u64().unwrap_or_default();
    let mut examples: Vec<_> = completeness["examples"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(escaped)
        .collect();
    if count > examples.len() as u64 {
        examples.push("...".to_owned());
    }
    let files = if count == 1 { "file has" } else { "files have" };
    format!(
        "{count} {files} the name and no edit ({})",
        examples.join(", ")
    )
}

/// Searches the files that the preview leaves alone.
fn mentions_without_edit(
    workspace: &Workspace,
    queried: &RelativePath,
    name: &str,
    preview: &Value,
) -> Mentions {
    let edited: BTreeSet<&str> = preview["edits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|edit| edit["path"].as_str())
        .collect();
    let mut mentions = Mentions::default();
    if Language::for_path(queried).is_none() {
        // Which other files could use the name is unknown.
        mentions.unchecked = 1;
        return mentions;
    }
    let group = LanguageGroup::of(queried);
    let deadline = Instant::now() + MAX_CHECK_TIME;
    let limits = WalkLimits::default();
    let root = workspace.root.clone();
    let skip_copies = !in_sibling_worktree(&root, queried);
    let Ok(walked) = walk_pruned(workspace, &limits, move |folder| {
        skip_copies && is_sibling_worktree(&root, &root.join(folder.as_str()))
    }) else {
        mentions.unchecked = 1;
        return mentions;
    };
    mentions.unchecked = walked.skipped.unreadable + walked.skipped.too_deep;
    if !walked.files.iter().any(|file| file.path == *queried) {
        // The folder of the queried file is ignored, so its neighbours were not searched.
        mentions.unchecked += 1;
    }
    let mut bytes = Vec::new();
    for file in walked.files {
        if edited.contains(file.path.as_str()) || !group.covers(&file.path) {
            continue;
        }
        bytes.clear();
        let read = !file.oversized
            && Instant::now() < deadline
            && open_regular_file(&workspace.root, &file.path)
                .ok()
                .flatten()
                .is_some_and(|open| {
                    open.take(limits.max_file_bytes)
                        .read_to_end(&mut bytes)
                        .is_ok()
                });
        // A NUL byte means UTF-16 or binary content, which this search cannot read.
        if !read || bytes.contains(&0) {
            mentions.unchecked += 1;
        } else if contains_name(&String::from_utf8_lossy(&bytes), name, group) {
            mentions.files.push(file.path);
        }
    }
    mentions
}
