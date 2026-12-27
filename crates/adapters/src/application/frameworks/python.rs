use super::{child, children, earlier_sibling, http_method, literal_path, text};
use crate::application::{AppCategory, Emitter};
use rhumbly_core::Certainty;
use tree_sitter::Node;

pub(super) fn visit(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    if node.kind() == "decorator"
        && let Some((path, method, args, certainty)) = route(node, source)
    {
        let Some(methods) = (method.is_none())
            .then(|| method_list(args, source))
            .flatten()
        else {
            emitter.emit(
                node.byte_range(),
                AppCategory::Route,
                path,
                method,
                certainty,
            );
            return;
        };
        for entry in children(methods).take(16) {
            if let Some(method) = literal_path(entry, source).and_then(http_method) {
                emitter.emit(
                    node.byte_range(),
                    AppCategory::Route,
                    path,
                    Some(method),
                    certainty,
                );
            }
        }
        if children(methods).nth(16).is_some() {
            emitter.truncate();
        }
    }
}

fn route<'tree, 'a>(
    node: Node<'tree>,
    source: &'a [u8],
) -> Option<(&'a str, Option<&'static str>, Node<'tree>, Certainty)> {
    let call = child(node, "call")?;
    let member = call
        .child_by_field_name("function")
        .filter(|node| node.kind() == "attribute")?;
    let receiver = text(member.child_by_field_name("object")?, source)?;
    let name = text(member.child_by_field_name("attribute")?, source)?;
    let method = if name == "route" {
        None
    } else {
        Some(http_method(name)?)
    };
    let args = call.child_by_field_name("arguments")?;
    let path = literal_path(children(args).next()?, source)?;
    if !path.starts_with('/') {
        return None;
    }
    let binding = earlier_sibling(node, |sibling| {
        let assignment = child(sibling, "assignment")?;
        (text(assignment.child_by_field_name("left")?, source)? == receiver).then_some(assignment)
    });
    let certainty = if let Some(binding) = binding {
        let value = binding
            .child_by_field_name("right")?
            .child_by_field_name("function")?;
        matches!(
            text(value, source)?,
            "FastAPI"
                | "APIRouter"
                | "Flask"
                | "Blueprint"
                | "fastapi.FastAPI"
                | "fastapi.APIRouter"
                | "flask.Flask"
                | "flask.Blueprint"
        )
        .then_some(Certainty::Explicit)?
    } else {
        matches!(receiver, "app" | "router" | "blueprint" | "bp").then_some(Certainty::Inferred)?
    };
    Some((path, method, args, certainty))
}

fn method_list<'tree>(args: Node<'tree>, source: &[u8]) -> Option<Node<'tree>> {
    children(args).take(32).find_map(|arg| {
        if arg.kind() != "keyword_argument"
            || text(arg.child_by_field_name("name")?, source)? != "methods"
        {
            return None;
        }
        arg.child_by_field_name("value")
            .filter(|value| matches!(value.kind(), "list" | "tuple"))
    })
}
