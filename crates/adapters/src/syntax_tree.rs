//! Bounded syntax inspection using the structural extractor grammars.

use crate::{AdapterError, ExtractLimits, Language, parse_with_dialect};
use serde::Serialize;
use std::time::Instant;
use tree_sitter::Node;

/// A syntax node in pre-order, with its depth and field relative to its parent.
#[derive(Serialize)]
pub struct AstNode {
    kind: String,
    start_byte: usize,
    end_byte: usize,
    named: bool,
    field: Option<String>,
    depth: usize,
}

/// Walks the syntax tree intersecting a half-open range (or containing a point).
pub fn syntax_nodes(
    language: Language,
    source: &[u8],
    start: usize,
    end: usize,
    depth: usize,
    limit: usize,
) -> Result<(Vec<AstNode>, bool), AdapterError> {
    let limits = ExtractLimits::default();
    if source.len() > limits.max_input_bytes {
        return Err(AdapterError::InputTooLarge);
    }
    let started = Instant::now();
    let (tree, _) = parse_with_dialect(language, source, started, limits.timeout)?;
    let mut cursor = tree.walk();
    let mut level = 0;
    let mut nodes = Vec::new();
    let mut truncated = false;
    loop {
        if started.elapsed() >= limits.timeout {
            return Err(AdapterError::Timeout);
        }
        let node = cursor.node();
        if intersects(node, start, end) {
            if nodes.len() == limit {
                return Ok((nodes, true));
            }
            nodes.push(AstNode {
                kind: node.kind().to_owned(),
                start_byte: node.start_byte(),
                end_byte: node.end_byte(),
                named: node.is_named(),
                field: cursor.field_name().map(str::to_owned),
                depth: level,
            });
            if level < depth && cursor.goto_first_child() {
                level += 1;
                continue;
            }
            truncated |= level == depth && node.child_count() > 0;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok((nodes, truncated));
            }
            level -= 1;
        }
    }
}

fn intersects(node: Node<'_>, start: usize, end: usize) -> bool {
    if start == end {
        node.start_byte() <= start && start <= node.end_byte()
    } else {
        node.start_byte() < end && start < node.end_byte()
    }
}
