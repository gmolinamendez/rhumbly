//! JavaScript and TypeScript scopes.

mod patterns;

use super::{
    bindings::Bindings,
    scan::{Allowance, Path, Range, field_text, range_of, walk},
};
use crate::{names, walk::script::is_top_level_arrow};
use patterns::{assigned, bind};
use rhumbly_core::Language;
use tree_sitter::Node;

/// Scopes of `var`. Every one of them is a block scope too.
const FUNCTION_SCOPES: &[&str] = &[
    "function_declaration",
    "generator_function_declaration",
    "function_expression",
    "generator_function",
    "arrow_function",
    "method_definition",
    "class_static_block",
    "internal_module",
    "module",
];
const BLOCK_SCOPES: &[&str] = &[
    "statement_block",
    "for_statement",
    "for_in_statement",
    "catch_clause",
    "class_body",
    "switch_body",
];

fn is_block_scope(kind: &str) -> bool {
    BLOCK_SCOPES.contains(&kind) || FUNCTION_SCOPES.contains(&kind)
}

/// Names that the file assigns outside a declaration, with the position of the assignment.
type Assignments = Vec<(String, usize)>;

pub(super) fn collect(
    root: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    let mut assignments = Assignments::new();
    walk(root, is_block_scope, allowance, |path, node, allowance| {
        visit(path, node, source, allowance, bindings, &mut assignments)
    })?;
    // A binding can follow the assignment, so the names resolve after the walk.
    for (name, position) in assignments {
        bindings.add_assignment(&name, position, range_of(root), allowance)?;
    }
    Some(())
}

fn visit(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
    assignments: &mut Assignments,
) -> Option<()> {
    match node.kind() {
        "with_statement" => bindings.open_scopes.push(range_of(node)),
        "call_expression" => {
            if let Some(func) = node.child_by_field_name("function")
                && func.kind() == "identifier"
                && names::source_text(source, func) == Some("eval")
            {
                let scope = range_of(path.enclosing(FUNCTION_SCOPES, allowance)?);
                bindings.open_scopes.push((node.end_byte(), scope.1));
            }
        }
        "function_declaration" | "generator_function_declaration" => {
            function(path, node, source, allowance, bindings)?;
        }
        "function_expression" | "generator_function" | "class" => {
            if let Some(name) = field_text(node, "name", source) {
                bindings.add_binding(name, range_of(node));
            }
            parameters(node, source, allowance, bindings)?;
        }
        "arrow_function" | "method_definition" => parameters(node, source, allowance, bindings)?,
        "variable_declarator" => variable(path, node, source, allowance, bindings)?,
        "for_in_statement" => {
            loop_variable(path, node, source, allowance, bindings, assignments)?;
        }
        "catch_clause" => {
            if let Some(parameter) = node.child_by_field_name("parameter") {
                bind(parameter, source, range_of(node), allowance, bindings)?;
            }
        }
        "import_clause" | "namespace_import" | "import_require_clause" | "import_specifier" => {
            import(path, node, source, allowance, bindings)?;
        }
        "assignment_expression" | "augmented_assignment_expression" => {
            if let Some(left) = node.child_by_field_name("left") {
                assigned(left, source, allowance, assignments)?;
            }
        }
        "update_expression" => {
            if let Some(argument) = node.child_by_field_name("argument") {
                assigned(argument, source, allowance, assignments)?;
            }
        }
        _ => declaration(path, node, source, allowance, bindings)?,
    }
    Some(())
}

fn function(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    if let Some(name) = field_text(node, "name", source) {
        let proven = !path.ancestor_is(1, "if_statement") && !path.ancestor_is(1, "else_clause");
        let scope = block(path, allowance)?;
        bindings.add_function(name, scope, node.start_byte(), proven);
        record_name(node, bindings);
        // Without strict mode a function in a block also replaces that name of the function around it.
        let around = range_of(path.enclosing(FUNCTION_SCOPES, allowance)?);
        if bindings.language == Language::JavaScript && around != scope {
            bindings.add_binding(name, around);
        }
    }
    parameters(node, source, allowance, bindings)
}

/// Keeps where the declaration writes its name, which is the name range of its symbol.
fn record_name(node: Node<'_>, bindings: &mut Bindings) {
    if let Some(name) = node.child_by_field_name("name") {
        bindings
            .function_names
            .insert(node.start_byte(), range_of(name));
    }
}

fn import(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    let name = if node.kind() == "import_specifier" {
        node.child_by_field_name("alias")
            .or_else(|| node.child_by_field_name("name"))
    } else {
        names::child(node, "identifier")
    };
    if let Some(name_node) = name
        && let Some(text) = names::source_text(source, name_node)
    {
        bindings.bind_or_import(text, range_of(name_node), block(path, allowance)?, false);
    }
    Some(())
}

fn block(path: &Path<'_>, allowance: &mut Allowance) -> Option<Range> {
    let scope = path
        .outer_scopes()
        .next()
        .or_else(|| path.ancestor(path.depth()));
    allowance.charge()?;
    scope.map(range_of)
}

fn parameters(
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    for field in ["parameter", "parameters"] {
        if let Some(pattern) = node.child_by_field_name(field) {
            bind(pattern, source, range_of(node), allowance, bindings)?;
        }
    }
    Some(())
}

fn variable(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    let Some(name) = node.child_by_field_name("name") else {
        return Some(());
    };
    // An exported declaration is one level deeper. No other place holds an indexed arrow function.
    if path.depth() <= 3 && is_top_level_arrow(node) {
        if let Some(name) = names::source_text(source, name) {
            bindings.add_function(name, block(path, allowance)?, node.start_byte(), true);
            record_name(node, bindings);
        }
        return Some(());
    }
    let scope = if path.ancestor_is(1, "variable_declaration") {
        range_of(path.enclosing(FUNCTION_SCOPES, allowance)?)
    } else {
        block(path, allowance)?
    };
    bind(name, source, scope, allowance, bindings)
}

fn loop_variable(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
    assignments: &mut Assignments,
) -> Option<()> {
    let Some(left) = node.child_by_field_name("left") else {
        return Some(());
    };
    let keyword = node
        .children(&mut node.walk())
        .map(|child| child.kind())
        .find(|kind| matches!(*kind, "var" | "let" | "const" | "using"));
    let scope = match keyword {
        Some("var") => range_of(path.enclosing(FUNCTION_SCOPES, allowance)?),
        Some(_) => range_of(node),
        None => return assigned(left, source, allowance, assignments),
    };
    bind(left, source, scope, allowance, bindings)
}

/// Classes, enums, namespaces, import aliases and ambient functions.
fn declaration(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    let binds = match node.kind() {
        "class_declaration"
        | "abstract_class_declaration"
        | "enum_declaration"
        | "internal_module"
        | "module"
        | "import_alias" => true,
        // Any other signature is an overload of a function in the same scope.
        "function_signature" => path.ancestor_is(1, "ambient_declaration"),
        _ => false,
    };
    if !binds {
        return Some(());
    }
    // Another block of the same namespace can export more names, here or in another file.
    if matches!(node.kind(), "internal_module" | "module") {
        bindings.open_scopes.push(range_of(node));
    }
    let name = node
        .child_by_field_name("name")
        .or_else(|| names::child(node, "identifier"));
    if let Some(name) = name.and_then(|name| names::source_text(source, name)) {
        bindings.add_binding(name, block(path, allowance)?);
    }
    Some(())
}
