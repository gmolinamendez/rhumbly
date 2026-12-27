//! Names that Python parameters, assignment targets and `case` patterns bind.

use super::{
    super::{
        bindings::Bindings,
        scan::{Allowance, Range, Step, bound_names},
    },
    Scope,
};
use tree_sitter::Node;

pub(super) fn parameters(
    list: Node<'_>,
    source: &[u8],
    scope: Range,
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    bound_names(list, source, allowance, parameter_step, |name, _| {
        bindings.add_binding(name, scope);
    })
}

pub(super) fn targets(
    target: Node<'_>,
    source: &[u8],
    scope: Scope,
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    bound_names(target, source, allowance, target_step, |name, _| {
        scope.bind(name, bindings);
    })
}

/// Binds the captures of a `case` clause.
pub(super) fn captures(
    clause: Node<'_>,
    source: &[u8],
    scope: Scope,
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    for pattern in clause.named_children(&mut clause.walk()) {
        if pattern.kind() != "case_pattern" {
            continue;
        }
        bound_names(pattern, source, allowance, capture_step, |name, _| {
            scope.bind(name, bindings);
        })?;
    }
    Some(())
}

fn parameter_step(node: Node<'_>) -> Step<'_> {
    match node.kind() {
        "identifier" => Step::Name,
        "default_parameter" | "typed_default_parameter" => {
            Step::Into(node.child_by_field_name("name"))
        }
        "typed_parameter" => Step::Except(node.child_by_field_name("type")),
        _ => Step::Except(None),
    }
}

fn target_step(node: Node<'_>) -> Step<'_> {
    match node.kind() {
        "identifier" => Step::Name,
        "attribute" | "subscript" => Step::Skip,
        _ => Step::Except(None),
    }
}

fn capture_step(node: Node<'_>) -> Step<'_> {
    match node.kind() {
        "identifier" => Step::Name,
        "attribute" => Step::Skip,
        // `case Color.RED` compares, `case color` captures.
        "dotted_name" if node.named_child_count() > 1 => Step::Skip,
        // The class or the keyword comes first.
        "class_pattern" | "keyword_pattern" => Step::Except(node.named_child(0)),
        _ => Step::Except(None),
    }
}
