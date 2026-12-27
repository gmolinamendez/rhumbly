use super::{child, children, http_method, literal_path, text};
use crate::application::{AppCategory, Emitter};
use rhumbly_core::Certainty;
use tree_sitter::Node;

pub(super) fn visit(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    let route = match node.kind() {
        "attribute_item" => attribute(node, source),
        "call_expression" => route_call(node, source),
        _ => None,
    };
    if let Some((path, method, certainty)) = route {
        emitter.emit(
            node.byte_range(),
            AppCategory::Route,
            path,
            method,
            certainty,
        );
    }
}

fn attribute<'a>(
    node: Node<'_>,
    source: &'a [u8],
) -> Option<(&'a str, Option<&'static str>, Certainty)> {
    let attr = child(node, "attribute")?;
    let name = text(children(attr).next()?, source)?;
    let (name, certainty) = match name.rsplit_once("::") {
        Some(("actix_web", name)) => (name, Certainty::Explicit),
        None => (name, Certainty::Inferred),
        _ => return None,
    };
    let method = http_method(name)?;
    let args = child(attr, "token_tree")?;
    let mut args = children(args);
    let path = literal_path(args.next()?, source)?;
    (path.starts_with('/') && args.next().is_none()).then_some((path, Some(method), certainty))
}

fn route_call<'a>(
    node: Node<'_>,
    source: &'a [u8],
) -> Option<(&'a str, Option<&'static str>, Certainty)> {
    let field = node
        .child_by_field_name("function")
        .filter(|node| node.kind() == "field_expression")?;
    if text(field.child_by_field_name("field")?, source)? != "route" {
        return None;
    }
    let mut arguments = children(node.child_by_field_name("arguments")?);
    let path = literal_path(arguments.next()?, source)?;
    let handler = arguments.next()?;
    let receiver = text(field.child_by_field_name("value")?, source)?;
    let method = handler_method(handler, source);
    let certainty = if [
        "Router::new(",
        "axum::Router::new(",
        "App::new(",
        "actix_web::App::new(",
        "web::scope(",
        "actix_web::web::scope(",
    ]
    .iter()
    .any(|prefix| receiver.starts_with(prefix))
    {
        Certainty::Explicit
    } else {
        matches!(receiver, "app" | "router" | "cfg").then_some(Certainty::Inferred)?
    };
    path.starts_with('/').then_some((path, method, certainty))
}

fn handler_method(node: Node<'_>, source: &[u8]) -> Option<&'static str> {
    let function = node.child_by_field_name("function")?;
    if function.kind() == "field_expression" {
        if text(function.child_by_field_name("field")?, source)? != "to" {
            return None;
        }
        let builder = function.child_by_field_name("value")?;
        let name = text(builder.child_by_field_name("function")?, source)?;
        return http_method(
            name.strip_prefix("actix_web::web::")
                .or_else(|| name.strip_prefix("web::"))?,
        );
    }
    let name = text(function, source)?;
    let name = name
        .strip_prefix("axum::routing::")
        .or_else(|| name.strip_prefix("routing::"))
        .unwrap_or(name);
    http_method(name)
}
