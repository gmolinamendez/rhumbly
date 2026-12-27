//! The compact text of a completeness report.

use super::conflict;
use crate::output::escaped;
use serde_json::Value;
use std::fmt::Write as _;

/// The warning line of a compact preview, empty when nothing suggests missing edits.
pub(in crate::semantic) fn warning(completeness: &Value, queried: &str) -> String {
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

/// The unedited lines that have the name, grouped by file, empty when there are none.
pub(in crate::semantic) fn possible_uses(completeness: &Value) -> String {
    let uses = completeness["possible_uses"].as_array();
    let Some(uses) = uses.filter(|uses| !uses.is_empty()) else {
        return String::new();
    };
    let mut text = String::from("\n  not edited, same name (check each):");
    let mut previous_file = None;
    let mut previous_line = None;
    for used in uses {
        let path = used["path"].as_str().unwrap_or_default();
        let line = used["line"].as_u64().unwrap_or_default();
        if previous_line.replace((path, line)) == Some((path, line)) {
            continue;
        }
        if previous_file.replace(path) != Some(path) {
            let _ = write!(text, "\n  {}", escaped(path));
        }
        let excerpt = used["text"].as_str().unwrap_or_default();
        let _ = write!(text, "\n    {line}  {}", escaped(excerpt));
    }
    let total = completeness["possible_uses_total"]
        .as_u64()
        .unwrap_or_default();
    if total > uses.len() as u64 {
        let _ = write!(text, "\n    ... {} more", total - uses.len() as u64);
    }
    text
}

fn describe_reason(reason: &str, completeness: &Value) -> String {
    match reason {
        "project_load_unconfirmed" => {
            "the server did not confirm that it loaded the project".to_owned()
        }
        "name_unknown" => "no name at this position to look for in other files".to_owned(),
        "name_in_other_files" => describe_files(completeness),
        "name_in_edited_files" => describe_edited_lines(completeness),
        "files_not_checked" => format!(
            "{} files or folders not searched",
            completeness["unchecked_files"]
        ),
        "preview_truncated" => "preview truncated".to_owned(),
        "changes_left_out" => "some proposed changes were left out".to_owned(),
        other => other.to_owned(),
    }
}

fn describe_edited_lines(completeness: &Value) -> String {
    let count = completeness["edited_lines"].as_u64().unwrap_or_default();
    let lines = if count == 1 {
        "line in edited files keeps"
    } else {
        "lines in edited files keep"
    };
    format!("{count} {lines} the name")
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
