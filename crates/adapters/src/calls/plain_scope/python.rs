mod patterns;

use super::{
    bindings::Bindings,
    scan::{Allowance, Path, Range, field_text, range_of, walk},
};
use crate::{import_names::is_overload_stub, names};
use patterns::{captures, parameters, targets};
use std::cmp::Reverse;
use tree_sitter::Node;

const SCOPES: &[&str] = &[
    "function_definition",
    "class_definition",
    "lambda",
    "list_comprehension",
    "dictionary_comprehension",
    "set_comprehension",
    "generator_expression",
];
/// A walrus inside a comprehension binds in the scope around it.
const WALRUS_SCOPES: &[&str] = &["function_definition", "class_definition", "lambda"];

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
        |path, node, allowance| {
            // Defaults, base classes and annotations belong to the scope around the definition.
            if WALRUS_SCOPES.contains(&node.kind())
                && let Some(body) = node.child_by_field_name("body")
            {
                bindings.python_scopes.push(range_of(body));
            }
            visit(path, node, source, allowance, bindings)
        },
    )?;
    // The body of a lambda in a default value comes after the body of its function in the walk.
    bindings
        .python_scopes
        .sort_unstable_by_key(|scope| (scope.0, Reverse(scope.1)));
    Some(())
}

/// The scope that a statement binds its names in.
#[derive(Clone, Copy)]
struct Scope {
    range: Range,
    is_class: bool,
}

impl Scope {
    fn around(path: &Path<'_>, kinds: &[&str], allowance: &mut Allowance) -> Option<Self> {
        let node = path.enclosing(kinds, allowance)?;
        let is_class = node.kind() == "class_definition";
        let body = node.child_by_field_name("body").filter(|_| is_class);
        Some(Self {
            range: range_of(body.unwrap_or(node)),
            is_class,
        })
    }

    fn bind(self, name: &str, bindings: &mut Bindings) {
        if self.is_class {
            bindings.add_class_binding(name, self.range);
        } else {
            bindings.add_binding(name, self.range);
        }
    }
}

fn visit(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    let target = match node.kind() {
        "function_definition" => return function(path, node, source, allowance, bindings),
        "lambda" => {
            return match node.child_by_field_name("parameters") {
                Some(list) => parameters(list, source, range_of(node), allowance, bindings),
                None => Some(()),
            };
        }
        "named_expression" => {
            if let Some(name) = field_text(node, "name", source) {
                Scope::around(path, WALRUS_SCOPES, allowance)?.bind(name, bindings);
            }
            return Some(());
        }
        "import_statement" | "import_from_statement" => {
            return import(path, node, source, allowance, bindings);
        }
        "global_statement" | "nonlocal_statement" => {
            for name in node.named_children(&mut node.walk()) {
                allowance.charge()?;
                let name = names::source_text(source, name).map(str::to_owned);
                bindings.rebound.extend(name);
            }
            return Some(());
        }
        "case_clause" => {
            let scope = Scope::around(path, SCOPES, allowance)?;
            return captures(node, source, scope, allowance, bindings);
        }
        "class_definition" => {
            type_parameters(node, source, allowance, bindings)?;
            node.child_by_field_name("name")
        }
        "assignment"
        | "augmented_assignment"
        | "for_statement"
        | "for_in_clause"
        | "type_alias_statement" => node.child_by_field_name("left"),
        "as_pattern" | "except_clause" => node.child_by_field_name("alias"),
        "delete_statement" => node.named_child(0),
        _ => None,
    };
    match target {
        Some(target) => {
            let scope = Scope::around(path, SCOPES, allowance)?;
            if target.kind() == "attribute"
                && let Some(dotted) = dotted_attribute_name(target, source)
            {
                scope.bind(&dotted, bindings);
            }
            targets(target, source, scope, allowance, bindings)
        }
        None => Some(()),
    }
}

fn function(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    if let Some(name) = field_text(node, "name", source) {
        let scope = Scope::around(path, SCOPES, allowance)?;
        if scope.is_class {
            scope.bind(name, bindings);
        } else {
            // Level of the body that holds the definition and its decorators.
            let body = if path.ancestor_is(1, "decorated_definition") {
                2
            } else {
                1
            };
            // A definition under `if`, `try` or a loop may not be the one that takes effect.
            let proven = path.depth() == body || path.ancestor_is(body + 1, "function_definition");
            bindings.add_function(name, scope.range, node.start_byte(), proven);
            if is_overload_stub(node, source) {
                bindings.overload_stubs.insert(node.start_byte());
            }
        }
    }
    type_parameters(node, source, allowance, bindings)?;
    match node.child_by_field_name("parameters") {
        Some(list) => parameters(list, source, range_of(node), allowance, bindings),
        None => Some(()),
    }
}

/// `def f[T]` and `class C[T]` bind `T` in the whole definition.
fn type_parameters(
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    let scope = Scope {
        range: range_of(node),
        is_class: false,
    };
    match node.child_by_field_name("type_parameters") {
        Some(list) => targets(list, source, scope, allowance, bindings),
        None => Some(()),
    }
}

fn import(
    path: &Path<'_>,
    node: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    let scope = Scope::around(path, SCOPES, allowance)?;
    let module = node.child_by_field_name("module_name");
    for part in node.named_children(&mut node.walk()) {
        allowance.charge()?;
        if Some(part) == module {
            continue;
        }
        match part.kind() {
            "wildcard_import" => bindings.star_imports.push((scope.range, node.start_byte())),
            "aliased_import" => {
                if let Some(alias) = part.child_by_field_name("alias")
                    && let Some(text) = names::source_text(source, alias)
                {
                    bindings.bind_or_import(text, range_of(alias), scope.range, scope.is_class);
                }
            }
            "dotted_name" | "identifier" => {
                let fallback = part.named_child(0).unwrap_or(part);
                let fallback_name = names::source_text(source, fallback).unwrap_or("");
                bindings.bind_or_import(fallback_name, range_of(part), scope.range, scope.is_class);
            }
            _ => {}
        }
    }
    Some(())
}

pub(crate) fn dotted_attribute_name(mut node: Node<'_>, source: &[u8]) -> Option<String> {
    let mut parts = Vec::new();
    for _ in 0..64 {
        match node.kind() {
            "identifier" => {
                parts.push(names::source_text(source, node)?);
                parts.reverse();
                return Some(parts.join("."));
            }
            "attribute" => {
                let attr = node.child_by_field_name("attribute")?;
                if attr.kind() != "identifier" {
                    return None;
                }
                parts.push(names::source_text(source, attr)?);
                node = node.child_by_field_name("object")?;
            }
            _ => return None,
        }
    }
    None
}
