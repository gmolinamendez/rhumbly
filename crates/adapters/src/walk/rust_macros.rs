//! Reparse a bounded macro payload as an expression list without expanding the macro.

use super::{Owner, Walker};
use crate::{calls, parse};
use rhumbly_core::{ByteRange, Language, ReceiverKind, ReferenceKind};
use std::time::Instant;
use tree_sitter::{Node, Tree};

const PREFIX: &[u8] = b"const _: () = [";
const MAX_PAYLOAD_BYTES: usize = 16 * 1024;
const FILE_PAYLOAD_BYTES: usize = 256 * 1024;
const MAX_NODES: usize = 4096;
const MAX_DEPTH: usize = 32;
const MAX_MACRO_NESTING: usize = 8;

pub(super) struct Macros {
    bytes_left: usize,
    started: Instant,
}

impl Macros {
    pub(super) fn new(started: Instant) -> Self {
        Self {
            bytes_left: FILE_PAYLOAD_BYTES,
            started,
        }
    }
}

impl Walker<'_> {
    pub(super) fn visit_macro_arguments(&mut self, node: Node<'_>, owner: Owner, depth: usize) {
        if self.language != Language::Rust || node.kind() != "macro_invocation" {
            return;
        }
        let mut ancestor = node.parent();
        while let Some(parent) = ancestor {
            if matches!(
                parent.kind(),
                "attribute_item" | "inner_attribute_item" | "macro_definition"
            ) {
                return;
            }
            ancestor = parent.parent();
        }
        let depth = self.limits.max_depth.saturating_sub(depth).min(MAX_DEPTH);
        self.macro_payload(
            self.source,
            node,
            MacroContext {
                offset: 0,
                anchor: node,
                owner,
                depth,
                nesting: MAX_MACRO_NESTING,
                lexical: true,
            },
        );
    }

    fn macro_payload(&mut self, source: &[u8], node: Node<'_>, context: MacroContext<'_>) {
        let Some(macro_name) = macro_name(node, source) else {
            return;
        };
        if matches!(macro_name, "stringify" | "quote" | "quote_spanned") {
            return;
        }
        let Some(tokens) = node.named_child(node.named_child_count().saturating_sub(1) as u32)
        else {
            return;
        };
        if context.nesting == 0
            || context.depth < 3
            || tokens.kind() != "token_tree"
            || tokens.has_error()
            || tokens.byte_range().len() > MAX_PAYLOAD_BYTES
            || !bounded(tokens, context.depth - 1)
        {
            return;
        }
        let Some(start) = tokens.start_byte().checked_add(1) else {
            return;
        };
        let Some(payload) = source.get(start..tokens.end_byte().saturating_sub(1)) else {
            return;
        };
        let Some((tree, wrapped)) = self.parse_payload(payload) else {
            return;
        };
        let Some(array) = expression_list(tree.root_node(), wrapped.len(), macro_name == "vec")
        else {
            return;
        };
        if bounded(array, context.depth - 1) {
            let offset = context.offset + start as i64 - PREFIX.len() as i64;
            self.walk_payload(
                array,
                &wrapped,
                MacroContext {
                    offset,
                    depth: context.depth - 1,
                    nesting: context.nesting - 1,
                    ..context
                },
            );
        }
    }

    fn parse_payload(&mut self, payload: &[u8]) -> Option<(Tree, Vec<u8>)> {
        self.macros.bytes_left = self.macros.bytes_left.checked_sub(payload.len().max(1))?;
        let mut wrapped = Vec::with_capacity(PREFIX.len() + payload.len() + 2);
        wrapped.extend_from_slice(PREFIX);
        wrapped.extend_from_slice(payload);
        wrapped.extend_from_slice(b"];");
        let tree = parse(
            Language::Rust,
            &wrapped,
            self.macros.started,
            self.limits.timeout,
        )
        .ok()?;
        Some((tree, wrapped))
    }

    fn walk_payload(&mut self, root: Node<'_>, source: &[u8], context: MacroContext<'_>) {
        let mut cursor = root.walk();
        let mut depth = 0;
        loop {
            let node = cursor.node();
            let mut context = context;
            context.depth -= depth;
            context.lexical &= lexical_context(node, root);
            self.payload_reference(source, node, context);
            self.macro_payload(source, node, context);
            if !matches!(
                node.kind(),
                "token_tree"
                    | "macro_definition"
                    | "attribute_item"
                    | "inner_attribute_item"
                    | "function_item"
            ) && cursor.goto_first_child()
            {
                depth += 1;
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() || cursor.node() == root {
                    return;
                }
                depth -= 1;
            }
        }
    }

    fn payload_reference(&mut self, source: &[u8], node: Node<'_>, context: MacroContext<'_>) {
        let Some(calls::Site::Named(name, receiver)) = calls::site(Language::Rust, node, source)
        else {
            return;
        };
        if self.reference_cap_reached() {
            self.note_skipped_reference();
            return;
        }
        let Some(range) = shifted(node, context.offset) else {
            return;
        };
        let Some(name_range) = shifted(name, context.offset) else {
            return;
        };
        let kind = if node.kind() == "macro_invocation" {
            ReferenceKind::MacroCall
        } else {
            ReferenceKind::Call
        };
        let Some(enclosing) = self.call_owner(range, context.owner) else {
            self.note_skipped_reference();
            return;
        };
        let Some(mut reference) = calls::reference(
            source,
            node,
            (name, receiver),
            enclosing,
            &mut self.receiver_types,
            kind,
            false,
        ) else {
            return;
        };
        reference.range = range;
        reference.name_range = name_range;
        if reference.receiver == ReceiverKind::Expression
            && context.lexical
            && let Some(receiver) = receiver
        {
            reference.receiver_type = self.receiver_types.infer_macro_receiver(
                self.source,
                context.anchor,
                source,
                receiver,
            );
        }
        if context.lexical {
            self.resolve_plain_call(node, name, context.anchor.start_byte(), &mut reference);
        }
        self.emit_reference(reference);
    }
}

#[derive(Clone, Copy)]
struct MacroContext<'tree> {
    offset: i64,
    anchor: Node<'tree>,
    owner: Owner,
    depth: usize,
    nesting: usize,
    lexical: bool,
}

fn shifted(node: Node<'_>, offset: i64) -> Option<ByteRange> {
    ByteRange::new(
        u64::try_from(node.start_byte() as i64 + offset).ok()?,
        u64::try_from(node.end_byte() as i64 + offset).ok()?,
    )
    .ok()
}

fn macro_name<'source>(node: Node<'_>, source: &'source [u8]) -> Option<&'source str> {
    if node.kind() != "macro_invocation" {
        return None;
    }
    let path = node.child_by_field_name("macro")?;
    crate::names::source_text(source, path.child_by_field_name("name").unwrap_or(path))
}

fn expression_list<'tree>(
    root: Node<'tree>,
    bytes: usize,
    allows_repeat: bool,
) -> Option<Node<'tree>> {
    if root.has_error() || root.named_child_count() != 1 {
        return None;
    }
    let item = root.named_child(0)?;
    let array = item.child_by_field_name("value")?;
    if array.kind() != "array_expression" || array.byte_range() != (PREFIX.len() - 1..bytes - 1) {
        return None;
    }
    if array.child_by_field_name("length").is_some() && !allows_repeat {
        return None;
    }
    Some(array)
}

fn bounded(root: Node<'_>, max_depth: usize) -> bool {
    let mut cursor = root.walk();
    let mut depth = 0;
    for _ in 0..MAX_NODES {
        if depth > max_depth {
            return false;
        }
        if cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() || cursor.node() == root {
                return true;
            }
            depth -= 1;
        }
    }
    false
}

// Bindings introduced inside reparsed code are not visible in the original syntax tree.
fn lexical_context(mut node: Node<'_>, root: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        if parent == root {
            return true;
        }
        if matches!(
            parent.kind(),
            "block"
                | "closure_expression"
                | "match_arm"
                | "if_expression"
                | "while_expression"
                | "for_expression"
                | "function_item"
        ) {
            return false;
        }
        node = parent;
    }
    false
}
