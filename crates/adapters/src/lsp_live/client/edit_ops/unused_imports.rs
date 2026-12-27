//! Diagnostic-grounded fallback for servers that offer no unused-import edit.

use super::{EditDocument, LiveLspClient, LspCodeActionPreview, LspCodeActionsPreview};
use super::{LspLiveError, LspRange, MAX_ACTION_BYTES, MAX_ACTIONS};
use crate::lsp_live::{byte_offset_to_utf16_position, lsp_range_to_byte_range};
use crate::{ExtractLimits, parse};
use rhumbly_core::{Language, language_for_path};
use serde_json::{Value, json};
use std::{collections::BTreeSet, ops::Range, time::Instant};
use tree_sitter::Node;

pub(super) fn supported(path: &rhumbly_core::RelativePath, kind: Option<&str>) -> bool {
    matches!(
        (language_for_path(path), kind),
        (
            Some(Language::Python | Language::Go | Language::CSharp | Language::Php),
            Some("quickfix")
        ) | (
            Some(Language::Rust | Language::Python | Language::CSharp | Language::Php),
            Some("source.organizeImports")
        )
    )
}

impl LiveLspClient {
    pub(super) fn unused_import_actions(
        &self,
        doc: &EditDocument<'_>,
        diagnostics: &[Value],
        kind: &str,
        limit: usize,
        deadline: Instant,
        result: &mut LspCodeActionsPreview,
    ) -> Result<(), LspLiveError> {
        let Some(language) = language_for_path(doc.path) else {
            return Ok(());
        };
        let limits = ExtractLimits::default();
        if doc.source.len() > limits.max_input_bytes || diagnostics.is_empty() {
            return Ok(());
        }
        let now = Instant::now();
        let Ok(tree) = parse(
            language,
            doc.source.as_bytes(),
            now,
            limits.timeout.min(deadline.saturating_duration_since(now)),
        ) else {
            return Ok(());
        };
        let mut seen = BTreeSet::new();
        let mut remaining = MAX_ACTION_BYTES;
        for action in &result.actions {
            remaining = remaining.saturating_sub(serde_json::to_vec(action)?.len() + 1);
        }
        for diagnostic in diagnostics.iter().take_while(|_| Instant::now() < deadline) {
            let Some((range, code)) = deletion(tree.root_node(), &doc.source, language, diagnostic)
            else {
                continue;
            };
            if !seen.insert((range.start, range.end)) {
                continue;
            }
            if result.actions.len() >= limit.min(MAX_ACTIONS) {
                result.truncated = true;
                break;
            }
            let position = |offset| {
                byte_offset_to_utf16_position(&doc.source, offset)
                    .ok_or(LspLiveError::InvalidPosition)
            };
            let range = LspRange {
                start: position(range.start)?,
                end: position(range.end)?,
            };
            let edit = json!({"changes":{(doc.uri.as_str()):[{"range": range, "newText": ""}]}});
            let action = LspCodeActionPreview {
                title: "Remove unused import (Rhumbly)".into(),
                kind: Some(kind.into()),
                is_preferred: None,
                disabled_reason: None,
                command_not_executed: None,
                source: Some("rhumbly"),
                synthesized_from_diagnostic: Some(code),
                preview: self.preview_edit(doc, &edit, limit)?,
            };
            let bytes = serde_json::to_vec(&action)?.len() + 1;
            if bytes > remaining {
                result.truncated = true;
                break;
            }
            remaining -= bytes;
            result.actions.push(action);
            result.unsupported = false;
        }
        Ok(())
    }
}

fn deletion(
    root: Node<'_>,
    source: &str,
    language: Language,
    diagnostic: &Value,
) -> Option<(Range<usize>, Value)> {
    let code = diagnostic
        .get("code")
        .filter(|code| code.is_string() || code.is_number());
    if !is_unused(language, diagnostic) {
        return None;
    }
    let range = serde_json::from_value(diagnostic["range"].clone()).ok()?;
    let range = lsp_range_to_byte_range(source, range)?;
    let start = usize::try_from(range.start()).ok()?;
    let end = usize::try_from(range.end()).ok()?;
    if start == end || source.get(start..end)?.contains('\n') {
        return None;
    }
    let mut node = root.descendant_for_byte_range(start, end)?;
    loop {
        if is_import(language, node.kind()) {
            break;
        }
        node = node.parent()?;
    }
    if node.has_error() || keeps_side_effects(node, source, language) {
        return None;
    }
    let code = code.cloned().unwrap_or_else(|| json!(1));
    let statement = node.byte_range();
    let text = source.get(statement.clone())?;
    if shared_import(language, node, text) {
        let selected = source.get(start..end)?;
        // A shared statement needs a complete entry and its separator in the
        // published range. Reparse the unchanged statement around that range.
        let entry = root.descendant_for_byte_range(start, end)?;
        if language == Language::Go
            && entry.kind() == "import_spec"
            && entry.byte_range() == (start..end)
        {
            return Some((start..end, code));
        }
        if !whole_item_with_comma(root, source, start..end, selected) {
            return None;
        }
        let mut remaining = text.to_owned();
        remaining.replace_range(start - statement.start..end - statement.start, "");
        let tree = parse(
            language,
            remaining.as_bytes(),
            Instant::now(),
            std::time::Duration::from_millis(25),
        )
        .ok()?;
        if !tree.root_node().has_error() && tree.root_node().named_child_count() == 1 {
            return Some((start..end, code));
        }
        return None;
    }
    if text.contains('\n') {
        return None;
    }
    let line_start = source[..statement.start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let line_end = source[statement.end..]
        .find('\n')
        .map_or(source.len(), |index| statement.end + index + 1);
    if source[line_start..statement.start].trim().is_empty()
        && source[statement.end..line_end].trim().is_empty()
        // Removing the sole statement of a Python suite would leave invalid syntax.
        && !(language == Language::Python && node.parent().is_some_and(|parent| {
            parent.kind() == "block" && parent.named_child_count() == 1
        }))
    {
        return Some((line_start..line_end, code));
    }
    (statement == (start..end) && language != Language::Python).then_some((statement, code))
}

fn whole_item_with_comma(
    root: Node<'_>,
    source: &str,
    range: Range<usize>,
    selected: &str,
) -> bool {
    let clean = selected.trim();
    let item = if let Some(item) = clean.strip_prefix(',') {
        item.trim()
    } else if let Some(item) = clean.strip_suffix(',') {
        item.trim()
    } else {
        return false;
    };
    let Some(offset) = source[range.clone()].find(item) else {
        return false;
    };
    let start = range.start + offset;
    let end = start + item.len();
    root.named_descendant_for_byte_range(start, end)
        .is_some_and(|node| {
            node.byte_range() == (start..end)
                && (node
                    .parent()
                    .is_some_and(|parent| parent.kind() == "use_list")
                    || node.parent().is_some_and(|parent| {
                        let mut cursor = parent.walk();
                        parent
                            .children_by_field_name("name", &mut cursor)
                            .any(|entry| entry == node)
                    }))
        })
}

fn shared_import(language: Language, node: Node<'_>, text: &str) -> bool {
    let mut cursor = node.walk();
    match language {
        Language::Go => node
            .named_children(&mut cursor)
            .any(|child| child.kind() == "import_spec_list"),
        Language::Rust => text.contains('{'),
        Language::Php => text.contains(['{', ',']),
        Language::Python => node.children_by_field_name("name", &mut cursor).count() > 1,
        _ => false,
    }
}

fn is_import(language: Language, kind: &str) -> bool {
    match language {
        Language::Python => matches!(kind, "import_statement" | "import_from_statement"),
        Language::Rust => kind == "use_declaration",
        Language::Go => kind == "import_declaration",
        Language::CSharp => kind == "using_directive",
        Language::Php => kind == "namespace_use_declaration",
        _ => false,
    }
}

pub(super) fn is_unused(language: Language, diagnostic: &Value) -> bool {
    diagnostic["tags"]
        .as_array()
        .is_some_and(|tags| tags.contains(&json!(1)))
        || diagnostic["code"]
            .as_str()
            .is_some_and(|code| known_code(language, code))
}

fn known_code(language: Language, code: &str) -> bool {
    match language {
        Language::Python => matches!(code, "F401" | "reportUnusedImport" | "unused-import"),
        Language::Rust => code == "unused_imports",
        Language::Go => matches!(code, "UnusedImport" | "unusedimport" | "unused_import"),
        Language::CSharp => matches!(code, "CS8019" | "IDE0005"),
        Language::Php => code == "worse.unused_import",
        _ => false,
    }
}

/// Re-exports and side-effect imports look unused to some servers but change
/// behaviour when removed, so Rhumbly never synthesizes a deletion for them.
fn keeps_side_effects(node: Node<'_>, source: &str, language: Language) -> bool {
    let mut cursor = node.walk();
    let children: Vec<_> = node.children(&mut cursor).collect();
    match language {
        Language::Rust => children
            .iter()
            .any(|child| child.kind() == "visibility_modifier"),
        Language::Go => {
            let spec_names = |spec: Node<'_>| {
                spec.child_by_field_name("name")
                    .and_then(|name| source.get(name.byte_range()))
                    .is_some_and(|name| matches!(name, "_" | "."))
            };
            spec_names(node) || children.iter().any(|child| spec_names(*child))
        }
        // `global using` applies to the whole project, not just this file.
        Language::CSharp => children.iter().any(|child| child.kind() == "global"),
        // Relative imports (`from . import x`, `from .mod import y`) are how
        // packages re-export names, so they are never deleted.
        Language::Python => {
            node.kind() == "import_from_statement"
                && node
                    .child_by_field_name("module_name")
                    .is_some_and(|module| module.kind() == "relative_import")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
