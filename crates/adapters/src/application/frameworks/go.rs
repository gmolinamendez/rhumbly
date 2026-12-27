use super::{children, http_method, literal_path, text};
use crate::application::{AppCategory, Emitter};
use rhumbly_core::Certainty;
use tree_sitter::Node;

pub(super) fn visit(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    if node.kind() == "call_expression"
        && let Some((path, method, certainty)) = route(node, source)
    {
        emitter.emit(
            node.byte_range(),
            AppCategory::Route,
            path,
            method,
            certainty,
        );
    }
}

fn route<'a>(
    node: Node<'_>,
    source: &'a [u8],
) -> Option<(&'a str, Option<&'static str>, Certainty)> {
    let selector = node
        .child_by_field_name("function")
        .filter(|node| node.kind() == "selector_expression")?;
    let receiver = text(selector.child_by_field_name("operand")?, source)?;
    let name = text(selector.child_by_field_name("field")?, source)?;
    let (mut method, certainty) = match (receiver, name) {
        ("http", "HandleFunc" | "Handle") => (None, Certainty::Explicit),
        ("mux", "HandleFunc" | "Handle") => (None, Certainty::Inferred),
        ("r" | "e" | "router" | "engine" | "group", name)
            if name.bytes().all(|byte| byte.is_ascii_uppercase()) =>
        {
            (Some(http_method(name)?), Certainty::Inferred)
        }
        _ => return None,
    };
    let mut arguments = children(node.child_by_field_name("arguments")?);
    let mut path = literal_path(arguments.next()?, source)?;
    arguments.next()?;
    if method.is_none()
        && let Some((verb, pattern)) = path.split_once(' ')
        && let Some(verb) = http_method(verb)
    {
        method = Some(verb);
        path = pattern;
    }
    path.starts_with('/').then_some((path, method, certainty))
}
