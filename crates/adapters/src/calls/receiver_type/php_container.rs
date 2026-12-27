//! Class named in a Laravel container call such as `app(Clock::class)`.
//!
//! `app` and the container's `make` return an instance of the class whose name they get. The class
//! must be written as `Clock::class`; a string or a variable names nothing. `resolve` is left out,
//! because projects often define a function of that name.

use super::Scan;
use crate::names;
use tree_sitter::Node;

/// The class name node when `node` asks the container for one class.
pub(super) fn class<'tree>(scan: &Scan<'_, '_>, node: Node<'tree>) -> Option<Node<'tree>> {
    let asks = match node.kind() {
        "function_call_expression" => function_is(scan, node, &["app"]),
        "member_call_expression" => {
            makes(scan, node) && container(scan, node.child_by_field_name("object")?)
        }
        "scoped_call_expression" => makes(scan, node) && scan.named(node, "scope", "App"),
        _ => false,
    };
    asks.then(|| first_class(scan, node))?
}

fn makes(scan: &Scan<'_, '_>, call: Node<'_>) -> bool {
    ["make", "makeWith"]
        .iter()
        .any(|name| scan.named(call, "name", name))
}

/// `app()`, `$app` or `$this->app`.
fn container(scan: &Scan<'_, '_>, node: Node<'_>) -> bool {
    match node.kind() {
        "function_call_expression" => {
            function_is(scan, node, &["app"])
                && node
                    .child_by_field_name("arguments")
                    .is_some_and(|arguments| arguments.named_child_count() == 0)
        }
        "variable_name" => scan.text(node) == Some("$app"),
        "member_access_expression" => {
            scan.named(node, "object", "$this") && scan.named(node, "name", "app")
        }
        _ => false,
    }
}

fn function_is(scan: &Scan<'_, '_>, call: Node<'_>, allowed: &[&str]) -> bool {
    call.child_by_field_name("function")
        .and_then(|function| scan.text(function))
        .is_some_and(|name| {
            let name = name.strip_prefix('\\').unwrap_or(name);
            allowed
                .iter()
                .any(|allowed| name.eq_ignore_ascii_case(allowed))
        })
}

/// `Clock` of a first positional argument `Clock::class`.
fn first_class<'tree>(scan: &Scan<'_, '_>, call: Node<'tree>) -> Option<Node<'tree>> {
    let argument = call.child_by_field_name("arguments")?.named_child(0)?;
    if argument.kind() != "argument" || argument.named_child_count() != 1 {
        return None;
    }
    let constant = argument.named_child(0)?;
    if constant.kind() != "class_constant_access_expression" {
        return None;
    }
    let (class, member) = (constant.named_child(0)?, constant.named_child(1)?);
    let is_class = names::source_text(scan.source, member)?.eq_ignore_ascii_case("class");
    (is_class && matches!(class.kind(), "name" | "qualified_name" | "relative_name"))
        .then_some(class)
}
