//! One bounded walk per function body that records, for every variable, how the body binds it.
//!
//! Receivers share these facts, so a body is walked once however many locals it has. The walk
//! charges its own allowance and fails closed when that runs out.

use super::super::shadow;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// Nodes all local-binding walks of one file may visit together. They have a budget of their own
/// so they cannot starve the receiver type hints that need the file-wide one.
const LOCALS_NODES: usize = 1_000_000;

pub(in crate::calls::receiver_type) struct Allowance(usize);

impl Default for Allowance {
    fn default() -> Self {
        Self(LOCALS_NODES)
    }
}

impl Allowance {
    fn charge(&mut self) -> Option<()> {
        self.0 = self.0.checked_sub(1)?;
        Some(())
    }
}

/// How a PHP function body binds one variable.
#[derive(Default)]
pub(super) struct PhpName {
    /// Every binding form that is not a plain assignment, and every assignment.
    pub(super) bindings: Vec<Binding>,
    /// Byte ranges of the places the bare variable is a call argument, where a by-reference
    /// parameter could rebind it.
    pub(super) arguments: Vec<(usize, usize)>,
}

pub(super) enum Binding {
    /// `$x = <right>;` as a statement of a block.
    Statement {
        assignment: (usize, usize),
        right: Located,
        block: (usize, usize),
    },
    /// Any other form that can bind the variable.
    Other,
}

/// A node found again by byte range and kind.
#[derive(Clone, Copy)]
pub(super) struct Located {
    pub(super) range: (usize, usize),
    pub(super) kind: u16,
}

impl Located {
    fn of(node: Node<'_>) -> Self {
        Self {
            range: (node.start_byte(), node.end_byte()),
            kind: node.kind_id(),
        }
    }

    pub(super) fn find<'tree>(self, root: Node<'tree>) -> Option<Node<'tree>> {
        let mut node = root.descendant_for_byte_range(self.range.0, self.range.1)?;
        while (node.start_byte(), node.end_byte(), node.kind_id())
            != (self.range.0, self.range.1, self.kind)
        {
            node = node.parent()?;
        }
        Some(node)
    }
}

pub(super) struct PhpFacts {
    /// `$$name`, `extract`, `parse_str`, `eval`, `include` or `require`: variables can change
    /// without any binding form the walk sees.
    pub(super) dynamic_scope: bool,
    pub(super) names: HashMap<String, PhpName>,
}

pub(super) fn php(allowance: &mut Allowance, source: &[u8], body: Node<'_>) -> Option<PhpFacts> {
    let mut facts = PhpFacts {
        dynamic_scope: false,
        names: HashMap::new(),
    };
    walk(allowance, body, |node| {
        let text = |node: Node<'_>| crate::names::source_text(source, node);
        match node.kind() {
            "dynamic_variable_name"
            | "include_expression"
            | "include_once_expression"
            | "require_expression"
            | "require_once_expression" => facts.dynamic_scope = true,
            "function_call_expression" => {
                facts.dynamic_scope |= node
                    .child_by_field_name("function")
                    .and_then(text)
                    .is_some_and(|name| {
                        ["extract", "parse_str", "eval"]
                            .iter()
                            .any(|dynamic| name.eq_ignore_ascii_case(dynamic))
                    });
            }
            "variable_name" => {
                if let (Some(name), Some(parent)) = (text(node), node.parent()) {
                    php_occurrence(
                        facts.names.entry(name.to_owned()).or_default(),
                        node,
                        parent,
                    );
                }
            }
            _ => {}
        }
    })?;
    Some(facts)
}

fn php_occurrence(name: &mut PhpName, node: Node<'_>, parent: Node<'_>) {
    let left = parent.child_by_field_name("left") == Some(node);
    match parent.kind() {
        "assignment_expression" if left => name.bindings.push(statement(parent)),
        "augmented_assignment_expression" if left => name.bindings.push(Binding::Other),
        "reference_assignment_expression" => name.bindings.push(Binding::Other),
        "argument" => name.arguments.push((node.start_byte(), node.end_byte())),
        _ if shadow::php_binds(parent, node) => name.bindings.push(Binding::Other),
        _ => {}
    }
}

fn statement(assignment: Node<'_>) -> Binding {
    let block = assignment
        .parent()
        .filter(|statement| statement.kind() == "expression_statement")
        .and_then(|statement| statement.parent())
        .filter(|block| block.kind() == "compound_statement");
    match (block, assignment.child_by_field_name("right")) {
        (Some(block), Some(right)) => Binding::Statement {
            assignment: (assignment.start_byte(), assignment.end_byte()),
            right: Located::of(right),
            block: (block.start_byte(), block.end_byte()),
        },
        _ => Binding::Other,
    }
}

/// The C# variables a body assigns again: any assignment, a deconstruction, or a `ref` or `out`
/// argument.
pub(super) fn csharp(
    allowance: &mut Allowance,
    source: &[u8],
    body: Node<'_>,
) -> Option<HashSet<String>> {
    let mut assigned = HashSet::new();
    walk(allowance, body, |node| match node.kind() {
        "assignment_expression" => {
            if let Some(left) = node.child_by_field_name("left") {
                csharp_targets(source, left, &mut assigned);
            }
        }
        "argument" => {
            if let Some(name) = by_reference(source, node) {
                assigned.insert(normalized(name).to_owned());
            }
        }
        _ => {}
    })?;
    Some(assigned)
}

fn csharp_targets(source: &[u8], left: Node<'_>, assigned: &mut HashSet<String>) {
    let Some(text) = crate::names::source_text(source, left) else {
        return;
    };
    match left.kind() {
        "identifier" => {
            assigned.insert(normalized(text).to_owned());
        }
        // A deconstruction can assign any variable it mentions.
        "tuple_expression" | "parenthesized_expression" => assigned.extend(
            text.split(|character: char| {
                !character.is_alphanumeric() && character != '_' && character != '@'
            })
            .filter(|token| !token.is_empty())
            .map(|token| normalized(token).to_owned()),
        ),
        _ => {}
    }
}

/// The variable of a `ref x` or `out x` argument: a `ref` or `out` token before a single
/// identifier expression.
fn by_reference<'source>(source: &'source [u8], argument: Node<'_>) -> Option<&'source str> {
    let mut modified = false;
    let mut expression = None;
    let mut cursor = argument.walk();
    for child in argument.children(&mut cursor) {
        match child.kind() {
            "ref" | "out" => modified = true,
            "name_colon" => {}
            _ if child.is_named() && expression.replace(child).is_some() => return None,
            _ => {}
        }
    }
    expression
        .filter(|expression| modified && expression.kind() == "identifier")
        .and_then(|expression| crate::names::source_text(source, expression))
}

fn normalized(name: &str) -> &str {
    name.strip_prefix('@').unwrap_or(name)
}

/// Depth-first walk of `root` and everything below it, one allowance charge per node.
fn walk<'tree>(
    allowance: &mut Allowance,
    root: Node<'tree>,
    mut visit: impl FnMut(Node<'tree>),
) -> Option<()> {
    let mut cursor = root.walk();
    loop {
        allowance.charge()?;
        visit(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() || cursor.node() == root {
                return Some(());
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn parse(source: &str) -> tree_sitter::Tree {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_php::LANGUAGE_PHP.into())
            .expect("php grammar");
        parser.parse(source, None).expect("parse")
    }

    #[test]
    fn an_exhausted_allowance_fails_closed_and_stays_exhausted() {
        let source = "<?php function f() { $a = 1; $a->b(); }";
        let tree = parse(source);
        let mut allowance = Allowance(3);
        assert!(php(&mut allowance, source.as_bytes(), tree.root_node()).is_none());
        assert!(allowance.charge().is_none());
        let mut ample = Allowance::default();
        assert!(php(&mut ample, source.as_bytes(), tree.root_node()).is_some());
    }
}
