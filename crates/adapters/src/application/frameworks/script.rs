use super::{child, children, earlier_sibling, http_method, literal_path, text};
use crate::application::{AppCategory, Emitter};
use rhumbly_core::Certainty;
use tree_sitter::Node;

pub(super) fn visit(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    match node.kind() {
        "call_expression" => {
            if let Some((path, method, certainty)) = route(node, source) {
                emitter.emit(
                    node.byte_range(),
                    AppCategory::Route,
                    path,
                    Some(method),
                    certainty,
                );
            }
        }
        "decorator" => {
            if let Some((path, method)) = nest_route(node, source) {
                emitter.emit(
                    node.byte_range(),
                    AppCategory::Route,
                    &path,
                    Some(method),
                    Certainty::Inferred,
                );
            }
        }
        _ => {}
    }
}

fn route<'a>(node: Node<'_>, source: &'a [u8]) -> Option<(&'a str, &'static str, Certainty)> {
    let member = node
        .child_by_field_name("function")
        .filter(|node| node.kind() == "member_expression")?;
    let receiver = text(member.child_by_field_name("object")?, source)?;
    let method = http_method(text(member.child_by_field_name("property")?, source)?)?;
    let mut args = children(node.child_by_field_name("arguments")?);
    let path = literal_path(args.next()?, source)?;
    args.next()?;
    if !path.starts_with('/') {
        return None;
    }
    let binding = earlier_sibling(node, |sibling| {
        if !matches!(
            sibling.kind(),
            "lexical_declaration" | "variable_declaration"
        ) {
            return None;
        }
        children(sibling).take(32).find(|declaration| {
            declaration
                .child_by_field_name("name")
                .and_then(|name| text(name, source))
                == Some(receiver)
        })
    });
    let certainty = if let Some(binding) = binding {
        let value = binding
            .child_by_field_name("value")?
            .child_by_field_name("function")?;
        matches!(
            text(value, source)?,
            "express" | "express.Router" | "Router" | "fastify" | "Fastify"
        )
        .then_some(Certainty::Explicit)?
    } else {
        matches!(receiver, "app" | "router" | "fastify").then_some(Certainty::Inferred)?
    };
    Some((path, method, certainty))
}

fn nest_route(node: Node<'_>, source: &[u8]) -> Option<(String, &'static str)> {
    let (name, path) = decorator(node, source)?;
    if !matches!(
        name,
        "Get" | "Post" | "Put" | "Patch" | "Delete" | "Head" | "Options"
    ) {
        return None;
    }
    let body = node
        .parent()
        .filter(|node| node.kind() == "class_body")
        .or_else(|| {
            node.parent()?
                .parent()
                .filter(|node| node.kind() == "class_body")
        })?;
    let class = body.parent()?;
    let prefix = [
        Some(class),
        class
            .parent()
            .filter(|node| node.kind() == "export_statement"),
    ]
    .into_iter()
    .flatten()
    .flat_map(children)
    .take(32)
    .filter(|node| node.kind() == "decorator")
    .find_map(|node| {
        let (name, prefix) = decorator(node, source)?;
        (name == "Controller").then_some(prefix)
    })?;
    let prefix = prefix.trim_matches('/');
    let path = path.trim_start_matches('/');
    let combined = match (prefix.is_empty(), path.is_empty()) {
        (true, _) => format!("/{path}"),
        (_, true) => format!("/{prefix}"),
        _ => format!("/{prefix}/{path}"),
    };
    Some((combined, http_method(name)?))
}

fn decorator<'a>(node: Node<'_>, source: &'a [u8]) -> Option<(&'a str, &'a str)> {
    let call = child(node, "call_expression")?;
    let name = text(call.child_by_field_name("function")?, source)?;
    let mut args = children(call.child_by_field_name("arguments")?);
    let path = match args.next() {
        Some(arg) => literal_path(arg, source)?,
        None => "",
    };
    args.next().is_none().then_some((name, path))
}
