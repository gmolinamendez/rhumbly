use super::{node_range, node_text, script::ScriptState};
use crate::calls::plain_scope::scan::{Allowance, Path};
use tree_sitter::Node;

pub(super) fn visit_assignment(
    path: &Path<'_>,
    node: Node<'_>,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let Some(left) = node.child_by_field_name("left") else {
        return Some(());
    };
    let Some(target) = classify_exports_lhs(left, state.source) else {
        return Some(());
    };
    let top_level = path.depth() == 2 && path.ancestor_is(1, "expression_statement");
    if !top_level || node.kind() != "assignment_expression" || node.has_error() {
        state.complete = false;
        return Some(());
    }
    let Some(right) = node.child_by_field_name("right") else {
        state.complete = false;
        return Some(());
    };
    match target {
        ExportsTarget::Property(prop) => {
            if right.kind() != "identifier" {
                match node_text(state.source, prop) {
                    Some(name) if !right.has_error() => state.export_opaque(name),
                    _ => state.complete = false,
                }
                return Some(());
            }
            let (Some(exported), Some(ident), Some(range)) = (
                node_text(state.source, prop),
                node_text(state.source, right),
                node_range(prop),
            ) else {
                state.complete = false;
                return Some(());
            };
            state.push_export_ident(exported.to_owned(), ident.to_owned(), range);
        }
        ExportsTarget::ModuleExports => {
            if right.kind() != "object" || right.has_error() {
                state.complete = false;
                return Some(());
            }
            visit_module_exports_object(right, allowance, state)?;
        }
        ExportsTarget::Other => state.complete = false,
    }
    Some(())
}

fn visit_module_exports_object(
    object: Node<'_>,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let mut entries = Vec::new();
    let mut opaque = Vec::new();
    let mut cursor = object.walk();
    for child in object.named_children(&mut cursor) {
        allowance.charge()?;
        if child.is_extra() {
            continue;
        }
        match child.kind() {
            "shorthand_property_identifier" => {
                let (Some(name), Some(range)) = (node_text(state.source, child), node_range(child))
                else {
                    state.complete = false;
                    return Some(());
                };
                entries.push((name.to_owned(), name.to_owned(), range));
            }
            "pair" => {
                let (Some(key), Some(val)) = (
                    child.child_by_field_name("key"),
                    child.child_by_field_name("value"),
                ) else {
                    state.complete = false;
                    return Some(());
                };
                if key.kind() != "property_identifier" {
                    state.complete = false;
                    return Some(());
                }
                if val.kind() != "identifier" {
                    opaque.push(key);
                    continue;
                }
                let (Some(exported), Some(ident), Some(range)) = (
                    node_text(state.source, key),
                    node_text(state.source, val),
                    node_range(child),
                ) else {
                    state.complete = false;
                    return Some(());
                };
                entries.push((exported.to_owned(), ident.to_owned(), range));
            }
            "method_definition" => match child.child_by_field_name("name") {
                Some(name) if name.kind() == "property_identifier" => opaque.push(name),
                _ => {
                    state.complete = false;
                    return Some(());
                }
            },
            _ => {
                state.complete = false;
                return Some(());
            }
        }
    }
    for name in opaque {
        match node_text(state.source, name) {
            Some(name) => state.export_opaque(name),
            None => state.complete = false,
        }
    }
    for (exported, ident, range) in entries {
        state.push_export_ident(exported, ident, range);
    }
    Some(())
}

enum ExportsTarget<'tree> {
    Property(Node<'tree>),
    ModuleExports,
    Other,
}

fn classify_exports_lhs<'tree>(node: Node<'tree>, source: &[u8]) -> Option<ExportsTarget<'tree>> {
    match node.kind() {
        "identifier" if node_text(source, node) == Some("exports") => Some(ExportsTarget::Other),
        "member_expression" => {
            let obj = node.child_by_field_name("object")?;
            let prop = node.child_by_field_name("property")?;
            if obj.kind() == "identifier" {
                match node_text(source, obj) {
                    Some("exports") => Some(if prop.kind() == "property_identifier" {
                        ExportsTarget::Property(prop)
                    } else {
                        ExportsTarget::Other
                    }),
                    Some("module") if node_text(source, prop) == Some("exports") => {
                        Some(ExportsTarget::ModuleExports)
                    }
                    _ => None,
                }
            } else if is_module_exports(obj, source) {
                Some(if prop.kind() == "property_identifier" {
                    ExportsTarget::Property(prop)
                } else {
                    ExportsTarget::Other
                })
            } else if rooted_in_exports(obj, source) {
                Some(ExportsTarget::Other)
            } else {
                None
            }
        }
        "subscript_expression" => {
            let obj = node.child_by_field_name("object")?;
            rooted_in_exports(obj, source).then_some(ExportsTarget::Other)
        }
        _ => None,
    }
}

fn is_module_exports(node: Node<'_>, source: &[u8]) -> bool {
    node.kind() == "member_expression"
        && node
            .child_by_field_name("object")
            .is_some_and(|o| o.kind() == "identifier" && node_text(source, o) == Some("module"))
        && node.child_by_field_name("property").is_some_and(|p| {
            p.kind() == "property_identifier" && node_text(source, p) == Some("exports")
        })
}

pub(super) fn rooted_in_exports(mut node: Node<'_>, source: &[u8]) -> bool {
    for _ in 0..64 {
        if node.kind() == "identifier" && node_text(source, node) == Some("exports") {
            return true;
        }
        if is_module_exports(node, source) {
            return true;
        }
        let Some(next) = node.child_by_field_name("object") else {
            return false;
        };
        node = next;
    }
    false
}
