use super::{
    node_range, node_text,
    script::{ScriptState, find_child, has_token, visit_import},
    script_require, string_specifier,
};
use crate::calls::plain_scope::scan::Allowance;
use rhumbly_core::{ByteRange, ExtractedImportName};
use tree_sitter::Node;

pub(super) fn visit(
    node: Node<'_>,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    if node.has_error() {
        state.complete = false;
        return Some(());
    }
    if has_token(node, "type") {
        return Some(());
    }
    if let Some(source_node) = node.child_by_field_name("source") {
        return visit_reexport(node, source_node, allowance, state);
    }
    if has_token(node, "default") {
        return visit_default_export(node, state);
    }
    if let Some(clause) = find_child(node, "export_clause") {
        return visit_local_export_clause(clause, allowance, state);
    }
    if let Some(decl) = node.child_by_field_name("declaration") {
        return visit_exported_declaration(decl, allowance, state);
    }
    if has_token(node, "=") {
        state.complete = false;
    }
    Some(())
}

fn visit_reexport(
    node: Node<'_>,
    source_node: Node<'_>,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let Some(module) = string_specifier(state.source, source_node) else {
        state.complete = false;
        return Some(());
    };
    if let Some(ns) = find_child(node, "namespace_export") {
        let Some(ident) = find_child(ns, "identifier") else {
            state.complete = false;
            return Some(());
        };
        let (Some(exported), Some(range)) = (node_text(state.source, ident), node_range(ns)) else {
            state.complete = false;
            return Some(());
        };
        state.push_direct(ExtractedImportName {
            local: None,
            exported: Some(exported.to_owned()),
            imported: "*".to_owned(),
            module: Some(module),
            range,
        });
        return Some(());
    }
    if let Some(clause) = find_child(node, "export_clause") {
        return visit_reexport_clause(clause, &module, allowance, state);
    }
    if has_token(node, "*") {
        let Some(range) = node_range(node) else {
            state.complete = false;
            return Some(());
        };
        state.push_direct(ExtractedImportName {
            local: None,
            exported: Some("*".to_owned()),
            imported: "*".to_owned(),
            module: Some(module),
            range,
        });
    }
    Some(())
}

fn visit_reexport_clause(
    clause: Node<'_>,
    module: &str,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let mut cursor = clause.walk();
    for spec in clause.named_children(&mut cursor) {
        allowance.charge()?;
        if spec.kind() != "export_specifier" || has_token(spec, "type") {
            continue;
        }
        let Some((imported, exported, range)) = export_specifier_names(spec, state.source) else {
            state.complete = false;
            continue;
        };
        state.push_direct(ExtractedImportName {
            local: None,
            exported: Some(exported),
            imported,
            module: Some(module.to_owned()),
            range,
        });
    }
    Some(())
}

fn visit_local_export_clause(
    clause: Node<'_>,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let mut cursor = clause.walk();
    for spec in clause.named_children(&mut cursor) {
        allowance.charge()?;
        if spec.kind() != "export_specifier" || has_token(spec, "type") {
            continue;
        }
        let Some((local_ref, exported, range)) = export_specifier_names(spec, state.source) else {
            state.complete = false;
            continue;
        };
        state.push_export_ident(exported, local_ref, range);
    }
    Some(())
}

fn export_specifier_names(spec: Node<'_>, source: &[u8]) -> Option<(String, String, ByteRange)> {
    let name_node = spec.child_by_field_name("name")?;
    if name_node.kind() != "identifier" {
        return None;
    }
    let alias_node = spec.child_by_field_name("alias");
    if alias_node.is_some_and(|node| node.kind() != "identifier") {
        return None;
    }
    let imported = node_text(source, name_node)?.to_owned();
    let exported = node_text(source, alias_node.unwrap_or(name_node))?.to_owned();
    let range = node_range(spec)?;
    Some((imported, exported, range))
}

fn visit_default_export(node: Node<'_>, state: &mut ScriptState<'_>) -> Option<()> {
    let Some(target) = node
        .child_by_field_name("declaration")
        .or_else(|| node.child_by_field_name("value"))
    else {
        return Some(());
    };
    match target.kind() {
        "function_declaration"
        | "generator_function_declaration"
        | "function_expression"
        | "generator_function"
        | "class_declaration"
        | "abstract_class_declaration"
        | "class" => {
            let Some(name_node) = target.child_by_field_name("name") else {
                return Some(());
            };
            let (Some(name), Some(range)) =
                (node_text(state.source, name_node), node_range(name_node))
            else {
                state.complete = false;
                return Some(());
            };
            state.push_direct(ExtractedImportName {
                local: None,
                exported: Some("default".to_owned()),
                imported: name.to_owned(),
                module: None,
                range,
            });
        }
        "identifier" => {
            let (Some(name), Some(range)) = (node_text(state.source, target), node_range(target))
            else {
                state.complete = false;
                return Some(());
            };
            state.push_export_ident("default".to_owned(), name.to_owned(), range);
        }
        _ => {}
    }
    Some(())
}

fn visit_exported_declaration(
    decl: Node<'_>,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    match decl.kind() {
        "interface_declaration" | "type_alias_declaration" | "ambient_declaration" => {}
        "function_declaration"
        | "generator_function_declaration"
        | "class_declaration"
        | "abstract_class_declaration"
        | "enum_declaration"
        | "internal_module"
        | "module" => {
            if let Some(name_node) = decl.child_by_field_name("name") {
                if let (Some(name), Some(range)) =
                    (node_text(state.source, name_node), node_range(name_node))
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
        }
        "lexical_declaration" | "variable_declaration" => {
            script_require::visit_top_var(decl, true, allowance, state)?;
        }
        "import_statement" => visit_import(decl, true, allowance, state)?,
        _ => {}
    }
    Some(())
}
