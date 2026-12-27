use super::{
    bindings::Bindings,
    scan::{Allowance, Path, Range, Step, bound_names, field_text, range_of, walk},
};
use crate::names;
use tree_sitter::Node;

const SCOPES: &[&str] = &[
    "block",
    "if_statement",
    "for_statement",
    "expression_switch_statement",
    "type_switch_statement",
    "select_statement",
    "expression_case",
    "default_case",
    "type_case",
    "communication_case",
];

/// Functions of the language. A file for old compilers often declares one of them, and the call
/// reaches that function only under the same build constraint.
const BUILTINS: &[&str] = &[
    "append", "cap", "clear", "close", "complex", "copy", "delete", "imag", "len", "make", "max",
    "min", "new", "panic", "print", "println", "real", "recover",
];

pub(super) fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name)
}

pub(super) fn collect(
    root: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    walk(
        root,
        |kind| SCOPES.contains(&kind),
        allowance,
        |path, node, allowance| visit(path, node, source, allowance, bindings),
    )
}

fn visit(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    match node.kind() {
        // An external test package shares the directory, not the names.
        "package_clause" => {
            let external = names::child(node, "package_identifier")
                .and_then(|name| names::source_text(source, name))
                .is_none_or(|name| name.ends_with("_test"));
            bindings.package_names &= !external;
        }
        "import_spec" => import(node, source, enclosing(path, allowance)?, bindings),
        "function_declaration" => {
            if let Some(name) = field_text(node, "name", source) {
                let file = enclosing(path, allowance)?;
                bindings.add_function(name, file, node.start_byte(), true);
            }
            signature(node, source, allowance, bindings)?;
        }
        "method_declaration" | "func_literal" => signature(node, source, allowance, bindings)?,
        "short_var_declaration" | "receive_statement" | "range_clause" => {
            if let Some(left) = node.child_by_field_name("left") {
                let scope = enclosing(path, allowance)?;
                bind(left, source, scope, allowance, bindings)?;
            }
        }
        "type_switch_statement" => {
            if let Some(alias) = node.child_by_field_name("alias") {
                bind(alias, source, range_of(node), allowance, bindings)?;
            }
        }
        "var_spec" | "const_spec" | "type_spec" | "type_alias" => {
            let scope = enclosing(path, allowance)?;
            declared(node, source, scope, allowance, bindings)?;
        }
        _ => {}
    }
    Some(())
}

fn enclosing(path: &Path<'_>, allowance: &mut Allowance) -> Option<Range> {
    path.enclosing(SCOPES, allowance).map(range_of)
}

fn import(node: Node<'_>, source: &[u8], scope: Range, bindings: &mut Bindings) {
    let range = range_of(node);
    match field_text(node, "name", source) {
        Some(".") => {
            bindings.package_names = false;
            bindings.has_dot_import = true;
        }
        Some("_") => {}
        Some(name) => bindings.bind_or_import(name, range, scope, false),
        None if bindings.has_import_node(range) => {
            bindings.bind_or_import("", range, scope, false);
        }
        None => import_path(node, source, scope, bindings),
    }
}

/// The package name is usually the last segment, or the one before a major version.
fn import_path(node: Node<'_>, source: &[u8], scope: Range, bindings: &mut Bindings) {
    let Some(path) = field_text(node, "path", source) else {
        return;
    };
    let segments = path.trim_matches(['"', '`']).rsplit('/').take(2);
    for name in segments.filter(|name| !name.is_empty()) {
        bindings.add_binding(name, scope);
    }
}

/// Parameters, type parameters, the receiver and named results.
fn signature(
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    for field in ["type_parameters", "receiver", "parameters", "result"] {
        let list = node
            .child_by_field_name(field)
            .filter(|list| matches!(list.kind(), "parameter_list" | "type_parameter_list"));
        let Some(list) = list else {
            continue;
        };
        for parameter in list.named_children(&mut list.walk()) {
            allowance.charge()?;
            declared(parameter, source, range_of(node), allowance, bindings)?;
            if field == "receiver"
                && let Some(ty) = parameter.child_by_field_name("type")
            {
                receiver_type_parameters(ty, source, range_of(node), allowance, bindings)?;
            }
        }
    }
    Some(())
}

/// `func (s Set[T])` declares `T`. A receiver without type arguments
/// yields the type's own name, which no function of the package can have.
fn receiver_type_parameters(
    ty: Node<'_>,
    source: &[u8],
    scope: Range,
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    bound_names(ty, source, allowance, receiver_step, |name, _| {
        bindings.add_binding(name, scope);
    })
}

/// Binds each `name` field of a declaration.
fn declared(
    node: Node<'_>,
    source: &[u8],
    scope: Range,
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    for name in node.children_by_field_name("name", &mut node.walk()) {
        allowance.charge()?;
        if let Some(name) = names::source_text(source, name) {
            bindings.add_binding(name, scope);
        }
    }
    Some(())
}

/// Binds an identifier or each identifier of an expression list.
fn bind(
    pattern: Node<'_>,
    source: &[u8],
    scope: Range,
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    bound_names(pattern, source, allowance, pattern_step, |name, _| {
        bindings.add_binding(name, scope);
    })
}

fn pattern_step(node: Node<'_>) -> Step<'_> {
    match node.kind() {
        "identifier" => Step::Name,
        "expression_list" => Step::Except(None),
        _ => Step::Skip,
    }
}

fn receiver_step(node: Node<'_>) -> Step<'_> {
    match node.kind() {
        "generic_type" => Step::Into(node.child_by_field_name("type_arguments")),
        "pointer_type" | "parenthesized_type" | "type_arguments" | "type_elem" => {
            Step::Except(None)
        }
        "type_identifier" => Step::Name,
        _ => Step::Skip,
    }
}
