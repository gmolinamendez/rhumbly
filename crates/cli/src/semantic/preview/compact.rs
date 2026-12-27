use crate::{output::escaped, semantic::completeness};
use serde_json::Value;
use std::fmt::Write as _;

pub(super) fn edits(result: &Value, queried: &str) -> anyhow::Result<String> {
    let mut text = completeness::warning(&result["completeness"], queried);
    let rejected = result["rejected"] == true;
    if let Some(file) = result["dependency_file"].as_str() {
        write!(
            text,
            "rename rejected: it would change the installed dependency {}, so the name belongs to that library",
            escaped(file)
        )?;
    } else {
        text.push_str(if rejected {
            "rename rejected: no rename is available at this position"
        } else {
            "edit preview"
        });
    }
    if let Some(server) = result["server"].as_str() {
        write!(text, "\nserver: {}", escaped(server))?;
    }
    if rejected {
        return Ok(text);
    }
    if let Some(actions) = result["actions"].as_array() {
        if actions.is_empty() {
            writeln!(text, "\nno code actions")?;
        }
        for action in actions {
            write!(
                text,
                "\n{}",
                escaped(action["title"].as_str().unwrap_or_default())
            )?;
            if let Some(kind) = action["kind"].as_str() {
                write!(text, " [{}]", escaped(kind))?;
            }
            if action["is_preferred"] == true {
                write!(text, " (preferred)")?;
            }
            if let Some(reason) = action["disabled_reason"].as_str() {
                write!(text, " (disabled: {})", escaped(reason))?;
            }
            if action["source"] == "rhumbly" {
                write!(
                    text,
                    " (rhumbly diagnostic {})",
                    escaped(&action["synthesized_from_diagnostic"].to_string())
                )?;
            }
            if let Some(command) = action["command_not_executed"].as_str() {
                write!(text, " (command_not_executed: {})", escaped(command))?;
            }
            write_workspace_edit(&mut text, &action["preview"])?;
        }
    } else {
        write_workspace_edit(&mut text, &result["preview"])?;
    }
    if result["truncated"] == true {
        write!(text, "\ntruncated")?;
    }
    text.push_str(&completeness::possible_uses(&result["completeness"]));
    Ok(text.trim_end().to_owned())
}

fn write_workspace_edit(text: &mut String, preview: &Value) -> anyhow::Result<()> {
    if preview.is_null() {
        return Ok(());
    }
    if let Some(edits) = preview["edits"].as_array() {
        write_text_edits(text, edits)?;
    }
    for operation in preview["unsupported_operations"]
        .as_array()
        .into_iter()
        .flatten()
    {
        write!(text, "\n  resource operation unsupported: {operation}")?;
    }
    if let Some(rejected) = preview["rejected_targets"]
        .as_u64()
        .filter(|count| *count > 0)
    {
        write!(text, "\n  rejected edits: {rejected}")?;
    }
    if preview["truncated"] == true {
        write!(text, "\n  truncated")?;
    }
    Ok(())
}

fn write_text_edits(text: &mut String, edits: &[Value]) -> anyhow::Result<()> {
    let mut previous_file = None;
    let mut previous_line = None;
    for edit in edits {
        let path = edit["path"]
            .as_str()
            .or_else(|| edit["external_path"].as_str())
            .unwrap_or_default();
        let replacement = edit["new_text"].as_str().unwrap_or_default();
        if let Some(line) = edit["line"].as_u64() {
            // The first edit of a line carries the excerpt with all of its edits.
            if previous_line.replace((path, line)) == Some((path, line)) {
                continue;
            }
            if previous_file.replace(path) != Some(path) {
                write!(text, "\n  {}", escaped(path))?;
            }
            match edit["resulting_line"].as_str() {
                Some(excerpt) => write!(text, "\n    {line}  {}", escaped(excerpt))?,
                None => write!(text, "\n    {line}  => {}", escaped(replacement))?,
            }
        } else {
            let range = &edit["byte_range"];
            write!(
                text,
                "\n  {} bytes {}..{} => {}",
                escaped(path),
                range["start"],
                range["end"],
                serde_json::to_string(&escaped(replacement))?
            )?;
        }
    }
    Ok(())
}
