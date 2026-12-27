use super::super::{argument, children, php, text};
use super::{Emitter, active, models::array_entries, relations::MAX_CHAIN, within_depth};
use crate::application::AppCategory::{ViewParameter, ViewReference};
use crate::php_names::Scope;
use rhumbly_core::Certainty::Explicit;
use tree_sitter::Node;

pub(super) fn reference(node: Node<'_>, source: &[u8], scope: &Scope, output: &mut Emitter) {
    let Some((view, kind, data)) = rendered_view(node, source, scope, output) else {
        return;
    };
    output.emit(node.byte_range(), ViewReference, view, Some(kind), Explicit);
    if let Some(data) = data {
        parameters(data, view, source, output);
    }
}

/// Reads `view(...)->with('key', $value)` and `->with(['key' => $value])`.
pub(super) fn chained_data(node: Node<'_>, source: &[u8], scope: &Scope, output: &mut Emitter) {
    if called_method(node, source) != Some("with") {
        return;
    }
    let Some(root) = view_receiver(node, source) else {
        return;
    };
    let Some((view, ..)) = rendered_view(root, source, scope, output) else {
        return;
    };
    let Some(data) = node
        .child_by_field_name("arguments")
        .and_then(|arguments| children(arguments).next())
        .and_then(positional)
    else {
        return;
    };
    parameter(data, view, source, output);
    parameters(data, view, source, output);
}

fn called_method<'src>(node: Node<'_>, source: &'src [u8]) -> Option<&'src str> {
    text(node.child_by_field_name("name")?, source)
}

/// Walks back over `with...()` calls, which return the same view.
fn view_receiver<'tree>(node: Node<'tree>, source: &[u8]) -> Option<Node<'tree>> {
    let mut root = node;
    for _ in 0..MAX_CHAIN {
        if root.kind() != "member_call_expression" {
            return Some(root);
        }
        if !called_method(root, source)?.starts_with("with") {
            return None;
        }
        root = root.child_by_field_name("object")?;
    }
    None
}

type RenderedView<'tree, 'src> = (&'src str, &'static str, Option<Node<'tree>>);

/// Returns the literal view name, how it is rendered, and its data argument.
fn rendered_view<'tree, 'src>(
    node: Node<'tree>,
    source: &'src [u8],
    scope: &Scope,
    output: &mut Emitter,
) -> Option<RenderedView<'tree, 'src>> {
    let (kind, index) = reference_kind(node, source, scope)?;
    let mut args = children(node.child_by_field_name("arguments")?);
    if index == 1 {
        args.next().and_then(positional)?;
    }
    let view = args
        .next()
        .and_then(positional)
        .filter(|node| within_depth(*node, output))
        .and_then(|node| php::literal(node, source))
        .filter(|view| !view.is_empty())?;
    Some((view, kind, args.next().and_then(positional)))
}

fn reference_kind(node: Node<'_>, source: &[u8], scope: &Scope) -> Option<(&'static str, usize)> {
    if node.kind() == "function_call_expression" {
        let name = node.child_by_field_name("function")?;
        return (matches!(name.kind(), "name" | "qualified_name")
            && scope.is_view_helper(text(name, source)?))
        .then_some(("view", 0));
    }
    if node.kind() != "scoped_call_expression" {
        return None;
    }
    let facade = node.child_by_field_name("scope")?;
    let method = node.child_by_field_name("name")?;
    if !matches!(facade.kind(), "name" | "qualified_name" | "relative_name")
        || method.kind() != "name"
    {
        return None;
    }
    let facade = scope.resolve(text(facade, source)?);
    match text(method, source)?.to_ascii_lowercase().as_str() {
        "make" if facade.eq_ignore_ascii_case("Illuminate\\Support\\Facades\\View") => {
            Some(("view", 0))
        }
        "view" if facade.eq_ignore_ascii_case("Illuminate\\Support\\Facades\\Route") => {
            Some(("route_view", 1))
        }
        _ => None,
    }
}

fn positional(node: Node<'_>) -> Option<Node<'_>> {
    (node.kind() == "argument" && node.child_by_field_name("name").is_none())
        .then(|| argument(node))
        .flatten()
        .filter(|value| value.kind() != "variadic_unpacking")
}

fn parameters(node: Node<'_>, view: &str, source: &[u8], output: &mut Emitter) {
    if node.kind() == "array_creation_expression" {
        for entry in array_entries(node) {
            if !active(output) || !within_depth(entry, output) {
                break;
            }
            let mut parts = children(entry);
            if let Some(key) = parts.next().filter(|_| parts.next().is_some()) {
                parameter(key, view, source, output);
            }
        }
    } else if node.kind() == "function_call_expression"
        && let Some(function) = node
            .child_by_field_name("function")
            .and_then(|node| text(node, source))
        && matches!(
            function.to_ascii_lowercase().as_str(),
            "compact" | "\\compact"
        )
        && let Some(arguments) = node.child_by_field_name("arguments")
    {
        for item in children(arguments) {
            if !active(output) || !within_depth(item, output) {
                break;
            }
            if let Some(value) = positional(item) {
                parameter(value, view, source, output);
            }
        }
    }
}

fn parameter(node: Node<'_>, view: &str, source: &[u8], output: &mut Emitter) {
    if within_depth(node, output)
        && let Some(key) = php::literal(node, source).filter(|key| !key.is_empty())
    {
        output.emit(
            node.byte_range(),
            ViewParameter,
            &format!("{view}.{key}"),
            None,
            Explicit,
        );
    }
}
