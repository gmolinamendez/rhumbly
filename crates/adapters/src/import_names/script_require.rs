use super::{
    node_range, node_text,
    script::{ScriptState, find_child},
    string_specifier,
};
use crate::calls::plain_scope::scan::{Allowance, range_of};
use rhumbly_core::ExtractedImportName;
use tree_sitter::Node;

pub(super) fn visit_top_var(
    decl: Node<'_>,
    exported: bool,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    if decl.has_error() {
        state.complete = false;
        return Some(());
    }
    let mut cursor = decl.walk();
    for child in decl.named_children(&mut cursor) {
        allowance.charge()?;
        if child.kind() != "variable_declarator" {
            continue;
        }
        let Some(name_node) = child.child_by_field_name("name") else {
            continue;
        };
        if let Some(value) = child.child_by_field_name("value")
            && is_require_call(value, state.source)
        {
            visit_require_declarator(
                decl.start_byte(),
                name_node,
                value,
                exported,
                allowance,
                state,
            )?;
            continue;
        }
        if exported {
            emit_exported_pattern(name_node, allowance, state)?;
        }
    }
    Some(())
}

fn is_require_call(node: Node<'_>, source: &[u8]) -> bool {
    node.kind() == "call_expression"
        && node.child_by_field_name("function").is_some_and(|func| {
            func.kind() == "identifier" && node_text(source, func) == Some("require")
        })
}

fn require_module(call: Node<'_>, source: &[u8]) -> Option<String> {
    let args = call.child_by_field_name("arguments")?;
    if args.kind() != "arguments" || args.named_child_count() != 1 {
        return None;
    }
    let mut cursor = args.walk();
    let arg = args.named_children(&mut cursor).find(|n| !n.is_extra())?;
    string_specifier(source, arg)
}

fn visit_require_declarator(
    stmt_start: usize,
    name_node: Node<'_>,
    call: Node<'_>,
    is_export: bool,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    // Without an export, a pattern that is not modelled only leaves its calls unproven.
    let Some(module) = require_module(call, state.source) else {
        state.complete &= !is_export;
        return Some(());
    };
    match name_node.kind() {
        "identifier" => {
            let (Some(local), Some(range)) =
                (node_text(state.source, name_node), node_range(name_node))
            else {
                state.complete &= !is_export;
                return Some(());
            };
            let exported = is_export.then(|| local.to_owned());
            state.record_import(
                local.to_owned(),
                exported,
                "*".to_owned(),
                module,
                range,
                (range_of(name_node), stmt_start),
            );
        }
        "object_pattern" => {
            visit_require_object(stmt_start, name_node, &module, is_export, allowance, state)?;
        }
        _ => state.complete &= !is_export,
    }
    Some(())
}

fn visit_require_object(
    stmt_start: usize,
    object: Node<'_>,
    module: &str,
    is_export: bool,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let mut cursor = object.walk();
    for prop in object.named_children(&mut cursor) {
        allowance.charge()?;
        match prop.kind() {
            "shorthand_property_identifier_pattern" => {
                let (Some(local), Some(range)) = (node_text(state.source, prop), node_range(prop))
                else {
                    state.complete &= !is_export;
                    continue;
                };
                let exported = is_export.then(|| local.to_owned());
                state.record_import(
                    local.to_owned(),
                    exported,
                    local.to_owned(),
                    module.to_owned(),
                    range,
                    (range_of(prop), stmt_start),
                );
            }
            "pair_pattern" => {
                let (Some(key), Some(val)) = (
                    prop.child_by_field_name("key"),
                    prop.child_by_field_name("value"),
                ) else {
                    state.complete &= !is_export;
                    continue;
                };
                if key.kind() != "property_identifier" || val.kind() != "identifier" {
                    state.complete &= !is_export;
                    continue;
                }
                let (Some(imported), Some(local), Some(range)) = (
                    node_text(state.source, key),
                    node_text(state.source, val),
                    node_range(prop),
                ) else {
                    state.complete &= !is_export;
                    continue;
                };
                let exported = is_export.then(|| local.to_owned());
                state.record_import(
                    local.to_owned(),
                    exported,
                    imported.to_owned(),
                    module.to_owned(),
                    range,
                    (range_of(val), stmt_start),
                );
            }
            _ => state.complete &= !is_export,
        }
    }
    Some(())
}

fn emit_exported_pattern(
    pattern: Node<'_>,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let mut stack = vec![pattern];
    while let Some(node) = stack.pop() {
        allowance.charge()?;
        match node.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                if let (Some(name), Some(range)) = (node_text(state.source, node), node_range(node))
                {
                    state.push_direct(ExtractedImportName {
                        local: None,
                        exported: Some(name.to_owned()),
                        imported: name.to_owned(),
                        module: None,
                        range,
                    });
                } else {
                    state.complete = false;
                }
            }
            "pair_pattern" => stack.extend(node.child_by_field_name("value")),
            "assignment_pattern" | "object_assignment_pattern" => {
                stack.extend(node.child_by_field_name("left"));
            }
            "object_pattern" | "array_pattern" | "rest_pattern" => {
                let mut cursor = node.walk();
                let children: Vec<_> = node.named_children(&mut cursor).collect();
                for child in children.into_iter().rev() {
                    stack.push(child);
                }
            }
            _ => {}
        }
    }
    Some(())
}

pub(super) fn visit_ts_import_require(
    stmt: Node<'_>,
    clause: Node<'_>,
    is_export: bool,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let module = clause
        .child_by_field_name("source")
        .and_then(|node| string_specifier(state.source, node));
    let ident = find_child(clause, "identifier");
    let (Some(module), Some(ident)) = (module, ident) else {
        state.complete = false;
        return Some(());
    };
    let (Some(local), Some(range)) = (node_text(state.source, ident), node_range(ident)) else {
        state.complete = false;
        return Some(());
    };
    state.record_import(
        local.to_owned(),
        is_export.then(|| local.to_owned()),
        "*".to_owned(),
        module,
        range,
        (range_of(ident), stmt.start_byte()),
    );
    Some(())
}
