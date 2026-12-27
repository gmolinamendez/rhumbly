//! Evidence that a rename preview may leave uses of the old name behind.
//!
//! A server can answer before its project is loaded, or for a file outside every project, and
//! its short answer looks like a complete one. The current files on disk are the second source.

mod conflict;
mod names;
mod report;
mod search;
mod uses;

use names::{LanguageGroup, Needle};
pub(super) use report::{possible_uses, warning};
use rhumbly_core::RelativePath;
use rhumbly_workspace::Workspace;
use serde::Serialize;
use serde_json::Value;

const MAX_EXAMPLES: usize = 5;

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
    /// Files that could not be read for the check, or changed since their edits.
    unchecked_files: usize,
    /// Uses of the old name that no edit touches.
    #[serde(flatten)]
    uses: uses::PossibleUses,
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
    let needle = Needle::at(source, offset, group);
    let mentions = needle
        .as_ref()
        .map_or_else(search::Mentions::default, |needle| {
            search::mentions(workspace, path, needle, &result["preview"])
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
        (needle.is_none(), "name_unknown"),
        (!mentions.files.is_empty(), "name_in_other_files"),
        (mentions.uses.edited_lines > 0, "name_in_edited_files"),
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
        uses: mentions.uses,
    })?;
    Ok(())
}
