use super::{Unsupported, array, offset};
use crate::{
    config::Capability,
    runner::{Fixture, json},
};
use anyhow::{Result, ensure};
use assert_cmd::Command;
use serde_json::Value;
use std::{fs, process::Output};

const DIAGNOSTIC_BYTES: usize = 65_536;

pub(super) fn run(
    row: &Capability,
    fixture: &Fixture,
    mut command: Command,
) -> Result<(Output, Result<()>)> {
    command.args(["--trust-lsp", "--timeout", "30"]);
    if row.id == "ide.reformat_file" {
        return formatting(fixture, command);
    }
    let language = fixture.language;
    let budget = DIAGNOSTIC_BYTES.to_string();
    let output = command
        .args(["--budget", &budget, "--language", language])
        .output()?;
    let verdict = json(&output).and_then(|report| {
        ensure!(
            output.stdout.len() <= DIAGNOSTIC_BYTES,
            "diagnostics exceeded budget"
        );
        let expected = &fixture.expected;
        ensure!(
            array(&report["files"][&expected.diagnostic_file], "diagnostics")
                .iter()
                .any(|diagnostic| diagnostic["severity"] == "error"
                    && diagnostic["line"] == expected.diagnostic_line),
            "expected the deliberate error in the diagnostics grouped by file"
        );
        Ok(())
    });
    Ok((output, verdict))
}

fn formatting(fixture: &Fixture, mut command: Command) -> Result<(Output, Result<()>)> {
    let path = &fixture.expected.source;
    let file = fixture.root.join(path);
    let symbol = &fixture.expected.symbol;
    let call = format!("{symbol}(");
    let unformatted = format!("{symbol}   (");
    let line = super::line_bounds(&fixture.source, fixture.expected.call_line);
    let Some((start, end)) = line else {
        anyhow::bail!("missing call line");
    };
    let mut source = fixture.source.clone();
    let replacement = source[start..end].replacen(&call, &unformatted, 1);
    ensure!(replacement.contains(&unformatted), "missing labeled call");
    source.replace_range(start..end, &replacement);
    fs::write(&file, &source)?;
    let output = command.args(["--path", path]).output()?;
    let verdict = json(&output).and_then(|report| {
        ensure!(
            fs::read_to_string(&file)? == source,
            "Rhumbly changed the source"
        );
        if report["reason"] == "unsupported_method" {
            return Err(Unsupported("server reports unsupported_method".to_owned()).into());
        }
        ensure!(
            apply_preview(&report["preview"], path, &source)
                .is_some_and(|updated| !updated.contains(&unformatted)),
            "expected the formatting preview to remove deliberate spacing"
        );
        Ok(())
    });
    Ok((output, verdict))
}

pub(super) fn apply_preview(preview: &Value, path: &str, source: &str) -> Option<String> {
    let mut result = source.to_owned();
    let hash = blake3::hash(source.as_bytes()).to_hex().to_string();
    let mut edits = Vec::new();
    for edit in array(preview, "edits") {
        if edit["path"] != path {
            continue;
        }
        if edit["file_hash"] != hash {
            return None;
        }
        let range = &edit["byte_range"];
        let start = offset(range, "start")?;
        let end = offset(range, "end")?;
        edits.push((start, end, edit["new_text"].as_str()?));
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort_unstable();
    let mut boundary = source.len();
    for (start, end, text) in edits.into_iter().rev() {
        if end > boundary || source.get(start..end).is_none() {
            return None;
        }
        result.replace_range(start..end, text);
        boundary = start;
    }
    Some(result)
}
