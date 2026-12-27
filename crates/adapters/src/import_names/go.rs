//! Extracts Go import name bindings (`local`, `imported = '*'`, `module = path`).

use super::{Collector, ExtractedImportNames, new_allowance, node_range, valid_text};
use crate::calls::plain_scope::scan::{Allowance, range_of, walk};
use rhumbly_core::ExtractedImportName;
use std::time::{Duration, Instant};
use tree_sitter::Node;

pub(super) fn extract(
    root: Node<'_>,
    source: &[u8],
    started: Instant,
    timeout: Duration,
) -> ExtractedImportNames {
    let mut allowance = new_allowance(started, timeout);
    let mut collector = Collector::new(root);
    // `import_names_complete` is not used for Go.
    collector.mark_incomplete();
    let _ = walk(
        root,
        |_| false,
        &mut allowance,
        |_path, node, allowance| visit(node, source, allowance, &mut collector),
    );
    collector.finish()
}

fn visit(
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    collector: &mut Collector,
) -> Option<()> {
    allowance.charge()?;
    if node.kind() != "import_spec" || node.has_error() {
        return Some(());
    }
    let alias = node
        .child_by_field_name("name")
        .and_then(|n| n.utf8_text(source).ok());
    if matches!(alias, Some("_" | ".")) {
        return Some(());
    }
    let path_node = node.child_by_field_name("path")?;
    let path = unquote_go_import(source, path_node)?;
    let local = match alias {
        Some(name) if valid_text(name) && name != "*" => name.to_owned(),
        Some(_) => return Some(()),
        None => default_package_name(&path)?,
    };
    let range = node_range(node)?;
    collector.push(
        ExtractedImportName {
            local: Some(local),
            exported: None,
            imported: "*".to_owned(),
            module: Some(path),
            range,
        },
        Some((range_of(node), node.start_byte())),
    );
    Some(())
}

fn unquote_go_import(source: &[u8], node: Node<'_>) -> Option<String> {
    let raw = node.utf8_text(source).ok()?;
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| raw.strip_prefix('`').and_then(|s| s.strip_suffix('`')))?;
    if !valid_text(inner) || inner.contains(['\\', '\n', '\r']) {
        return None;
    }
    Some(inner.to_owned())
}

fn default_package_name(path: &str) -> Option<String> {
    let mut trimmed = path.trim_end_matches('/');
    if let Some((prefix, last)) = trimmed.rsplit_once('/')
        && is_major_version_segment(last)
        && !prefix.is_empty()
    {
        trimmed = prefix;
    }
    let segment = trimmed.rsplit('/').next()?;
    let base = strip_dot_version_suffix(segment);
    (valid_text(base) && base != "*").then(|| base.to_owned())
}

fn is_major_version_segment(seg: &str) -> bool {
    let Some(digits) = seg.strip_prefix('v') else {
        return false;
    };
    !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits.len() > 1 || digits.as_bytes()[0] >= b'2')
}

fn strip_dot_version_suffix(seg: &str) -> &str {
    if let Some((prefix, suffix)) = seg.rsplit_once('.')
        && !prefix.is_empty()
        && let Some(digits) = suffix.strip_prefix('v')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        return prefix;
    }
    seg
}
