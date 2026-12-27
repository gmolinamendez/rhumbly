use super::{
    Collector, ExtractedImportNames, new_allowance, node_range, node_text, normalized_text,
};
use crate::calls::plain_scope::scan::{Allowance, Path, range_of, walk};
use rhumbly_core::ExtractedImportName;
use std::time::{Duration, Instant};
use tree_sitter::Node;

const INNER_SCOPES: &[&str] = &["function_definition", "class_definition", "lambda"];

pub(super) fn extract(
    root: Node<'_>,
    source: &[u8],
    started: Instant,
    timeout: Duration,
) -> ExtractedImportNames {
    let mut allowance = new_allowance(started, timeout);
    let mut collector = Collector::new(root);
    let finished = walk(
        root,
        |kind| INNER_SCOPES.contains(&kind),
        &mut allowance,
        |path, node, allowance| visit(path, node, source, allowance, &mut collector),
    )
    .is_some();
    if !finished {
        collector.mark_incomplete();
    }
    collector.finish()
}

fn at_module_level(path: &Path<'_>) -> bool {
    !path
        .outer_scopes()
        .any(|scope| INNER_SCOPES.contains(&scope.kind()))
}

fn visit(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    collector: &mut Collector,
) -> Option<()> {
    match node.kind() {
        "import_from_statement" => {
            visit_import_from(node, source, at_module_level(path), allowance, collector)?;
        }
        "import_statement" => {
            visit_import(node, source, at_module_level(path), allowance, collector)?;
        }
        "function_definition" if at_module_level(path) => {
            if !is_overload_stub(node, source) {
                visit_module_def(node, source, collector);
            }
        }
        // `globals()[name] = value` can replace any name of the module.
        "call" if is_globals_call(node, source) => collector.mark_incomplete(),
        "class_definition" if at_module_level(path) => {
            visit_module_def(node, source, collector);
        }
        _ => {}
    }
    Some(())
}

fn is_globals_call(call: Node<'_>, source: &[u8]) -> bool {
    let is_globals = call
        .child_by_field_name("function")
        .is_some_and(|function| node_text(source, function) == Some("globals"));
    // Reading a name, as in `globals()[name]` or `globals().get(name)`, changes nothing.
    is_globals
        && call.parent().is_some_and(|parent| match parent.kind() {
            "subscript" => parent.parent().is_some_and(|statement| {
                matches!(statement.kind(), "assignment" | "augmented_assignment")
                    && statement.child_by_field_name("left") == Some(parent)
                    || statement.kind() == "delete_statement"
            }),
            "attribute" => !matches!(
                parent
                    .child_by_field_name("attribute")
                    .and_then(|name| node_text(source, name)),
                Some("get" | "keys" | "values" | "items" | "copy")
            ),
            _ => true,
        })
}

pub(crate) fn is_overload_stub(node: Node<'_>, source: &[u8]) -> bool {
    let Some(parent) = node
        .parent()
        .filter(|parent| parent.kind() == "decorated_definition")
    else {
        return false;
    };
    if parent.child_by_field_name("definition") != Some(node) {
        return false;
    }
    let mut cursor = parent.walk();
    parent
        .named_children(&mut cursor)
        .filter(|child| child.kind() == "decorator")
        .any(|decorator| decorator_is_overload(decorator, source))
}

fn decorator_is_overload(decorator: Node<'_>, source: &[u8]) -> bool {
    if decorator.has_error() {
        return false;
    }
    let mut cursor = decorator.walk();
    let Some(expr) = decorator
        .named_children(&mut cursor)
        .find(|child| !child.is_extra())
    else {
        return false;
    };
    match expr.kind() {
        "identifier" => node_text(source, expr) == Some("overload"),
        "attribute" => {
            let Some(attr) = expr.child_by_field_name("attribute") else {
                return false;
            };
            if node_text(source, attr) != Some("overload") {
                return false;
            }
            let mut current = expr.child_by_field_name("object");
            for _ in 0..64 {
                let Some(obj) = current else {
                    return false;
                };
                match obj.kind() {
                    "identifier" => return true,
                    "attribute" => current = obj.child_by_field_name("object"),
                    _ => return false,
                }
            }
            false
        }
        _ => false,
    }
}

fn visit_module_def(node: Node<'_>, source: &[u8], collector: &mut Collector) {
    let Some(name_node) = node.child_by_field_name("name") else {
        collector.mark_incomplete();
        return;
    };
    if name_node.has_error() {
        collector.mark_incomplete();
        return;
    }
    let (Some(name), Some(range)) = (node_text(source, name_node), node_range(name_node)) else {
        collector.mark_incomplete();
        return;
    };
    collector.push(
        ExtractedImportName {
            local: None,
            exported: Some(name.to_owned()),
            imported: name.to_owned(),
            module: None,
            range,
        },
        None,
    );
}

fn visit_import_from(
    node: Node<'_>,
    source: &[u8],
    module_level: bool,
    allowance: &mut Allowance,
    collector: &mut Collector,
) -> Option<()> {
    if node.has_error() {
        collector.mark_incomplete();
        return Some(());
    }
    let Some(module_node) = node.child_by_field_name("module_name") else {
        collector.mark_incomplete();
        return Some(());
    };
    let Some(module) = normalized_text(source, module_node) else {
        collector.mark_incomplete();
        return Some(());
    };
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        allowance.charge()?;
        if child == module_node || child.is_extra() {
            continue;
        }
        match child.kind() {
            "wildcard_import" => collector.mark_incomplete(),
            "aliased_import" => {
                let (Some(orig), Some(alias)) = (
                    child.child_by_field_name("name"),
                    child.child_by_field_name("alias"),
                ) else {
                    collector.mark_incomplete();
                    continue;
                };
                let (Some(imported), Some(local), Some(range)) = (
                    normalized_text(source, orig),
                    node_text(source, alias),
                    node_range(child),
                ) else {
                    collector.mark_incomplete();
                    continue;
                };
                let exported = module_level.then(|| local.to_owned());
                collector.push(
                    ExtractedImportName {
                        local: Some(local.to_owned()),
                        exported,
                        imported,
                        module: Some(module.clone()),
                        range,
                    },
                    Some((range_of(alias), node.start_byte())),
                );
            }
            "dotted_name" | "identifier" => {
                let (Some(name), Some(range)) = (normalized_text(source, child), node_range(child))
                else {
                    collector.mark_incomplete();
                    continue;
                };
                let exported = module_level.then(|| name.clone());
                collector.push(
                    ExtractedImportName {
                        local: Some(name.clone()),
                        exported,
                        imported: name,
                        module: Some(module.clone()),
                        range,
                    },
                    Some((range_of(child), node.start_byte())),
                );
            }
            _ => {}
        }
    }
    Some(())
}

fn visit_import(
    node: Node<'_>,
    source: &[u8],
    module_level: bool,
    allowance: &mut Allowance,
    collector: &mut Collector,
) -> Option<()> {
    if node.has_error() {
        collector.mark_incomplete();
        return Some(());
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        allowance.charge()?;
        if child.is_extra() {
            continue;
        }
        match child.kind() {
            "aliased_import" => {
                let (Some(mod_node), Some(alias)) = (
                    child.child_by_field_name("name"),
                    child.child_by_field_name("alias"),
                ) else {
                    collector.mark_incomplete();
                    continue;
                };
                let (Some(module), Some(local), Some(range)) = (
                    normalized_text(source, mod_node),
                    node_text(source, alias),
                    node_range(child),
                ) else {
                    collector.mark_incomplete();
                    continue;
                };
                let exported = module_level.then(|| local.to_owned());
                collector.push(
                    ExtractedImportName {
                        local: Some(local.to_owned()),
                        exported,
                        imported: "*".to_owned(),
                        module: Some(module),
                        range,
                    },
                    Some((range_of(alias), node.start_byte())),
                );
            }
            "dotted_name" | "identifier" => {
                let (Some(module), Some(range)) =
                    (normalized_text(source, child), node_range(child))
                else {
                    collector.mark_incomplete();
                    continue;
                };
                let exported = (module_level && !module.contains('.')).then(|| module.clone());
                collector.push(
                    ExtractedImportName {
                        local: Some(module.clone()),
                        exported,
                        imported: "*".to_owned(),
                        module: Some(module),
                        range,
                    },
                    Some((range_of(child), node.start_byte())),
                );
            }
            _ => {}
        }
    }
    Some(())
}
