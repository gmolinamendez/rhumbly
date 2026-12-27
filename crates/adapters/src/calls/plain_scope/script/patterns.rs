//! Names that JavaScript and TypeScript patterns bind or assign.

use super::{
    super::{
        bindings::Bindings,
        scan::{Allowance, Range, Step, bound_names},
    },
    Assignments,
};
use tree_sitter::Node;

pub(super) fn bind(
    pattern: Node<'_>,
    source: &[u8],
    scope: Range,
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    bound_names(pattern, source, allowance, script_step, |name, range| {
        bindings.bind_or_import(name, range, scope, false);
    })
}

pub(super) fn assigned(
    target: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    assignments: &mut Assignments,
) -> Option<()> {
    bound_names(target, source, allowance, script_step, |name, range| {
        assignments.push((name.to_owned(), range.0));
    })
}

fn script_step(node: Node<'_>) -> Step<'_> {
    match node.kind() {
        "identifier" | "shorthand_property_identifier_pattern" => Step::Name,
        "member_expression"
        | "subscript_expression"
        | "type_annotation"
        | "type_parameters"
        | "accessibility_modifier"
        | "override_modifier"
        | "decorator" => Step::Skip,
        // A default value or a property key binds nothing.
        "assignment_pattern" | "object_assignment_pattern" => {
            Step::Into(node.child_by_field_name("left"))
        }
        "pair_pattern" => Step::Into(node.child_by_field_name("value")),
        "required_parameter" | "optional_parameter" => {
            Step::Into(node.child_by_field_name("pattern"))
        }
        _ => Step::Except(None),
    }
}
