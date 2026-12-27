//! Recognizes Eloquent relation calls returned by model methods.

use super::super::{children, text};
use super::{Emitter, active, within_depth};
use tree_sitter::Node;

pub(in crate::application::frameworks) const RELATIONS: &[&str] = &[
    "belongsTo",
    "belongsToMany",
    "hasMany",
    "hasManyThrough",
    "hasOne",
    "hasOneThrough",
    "morphedByMany",
    "morphMany",
    "morphOne",
    "morphTo",
    "morphToMany",
];

/// Collects returned expressions, excluding those of nested functions and classes.
pub(super) fn returned_values<'tree>(node: Node<'tree>, output: &mut Emitter) -> Vec<Node<'tree>> {
    let mut values = Vec::new();
    collect(node, output, &mut values);
    values
}

fn collect<'tree>(node: Node<'tree>, output: &mut Emitter, values: &mut Vec<Node<'tree>>) {
    if !active(output) || !within_depth(node, output) {
        return;
    }
    match node.kind() {
        "return_statement" => values.extend(children(node).next()),
        "anonymous_function"
        | "arrow_function"
        | "function_definition"
        | "class_declaration"
        | "anonymous_class" => {}
        _ => {
            for part in children(node) {
                collect(part, output, values);
            }
        }
    }
}

/// Longest chain of calls followed from an expression back to its receiver.
pub(super) const MAX_CHAIN: usize = 64;

/// Returns the relation method and its arguments for `$this->relation(...)`, looking
/// through chained calls that still return the relation.
pub(super) fn call<'tree, 'src>(
    mut node: Node<'tree>,
    source: &'src [u8],
) -> Option<(&'src str, Node<'tree>)> {
    for _ in 0..MAX_CHAIN {
        if node.kind() != "member_call_expression" {
            return None;
        }
        let member = node.child_by_field_name("name")?;
        if member.kind() != "name" {
            return None;
        }
        let name = text(member, source)?;
        let object = node.child_by_field_name("object")?;
        if object.kind() == "variable_name" {
            if text(object, source)? != "$this" {
                return None;
            }
            return RELATIONS
                .contains(&name)
                .then_some((name, node.child_by_field_name("arguments")?));
        }
        if !keeps_relation(name) {
            return None;
        }
        node = object;
    }
    None
}

/// Constraints and options return the relation. Calls such as `first()` or `count()`
/// run the query, so the method is not a relation.
fn keeps_relation(name: &str) -> bool {
    matches!(
        name,
        "as" | "chaperone"
            | "distinct"
            | "inverse"
            | "latest"
            | "latestOfMany"
            | "limit"
            | "ofMany"
            | "oldest"
            | "oldestOfMany"
            | "one"
            | "onlyTrashed"
            | "select"
            | "take"
            | "using"
            | "with"
            | "withCount"
            | "withDefault"
            | "withoutGlobalScope"
            | "withoutGlobalScopes"
            | "withPivot"
            | "withPivotValue"
            | "withTimestamps"
            | "withTrashed"
    ) || ["where", "orWhere", "orderBy"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}
