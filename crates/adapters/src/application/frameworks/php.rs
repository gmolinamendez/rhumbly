use super::{argument, children, quoted, text};
use crate::application::{AppCategory, Emitter};
use rhumbly_core::Certainty::Explicit;
use tree_sitter::Node;

pub(super) fn visit(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    match node.kind() {
        "attribute" => symfony_route(node, source, emitter),
        "scoped_call_expression" => laravel_route(node, source, emitter),
        "member_call_expression" => binding(node, source, emitter),
        _ => {}
    }
}

fn symfony_route(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    let route = (|| {
        let name = text(children(node).next()?, source)?;
        if !matches!(
            name.trim_start_matches('\\'),
            "Route"
                | "Symfony\\Component\\Routing\\Attribute\\Route"
                | "Symfony\\Component\\Routing\\Annotation\\Route"
        ) {
            return None;
        }
        let arguments = node.child_by_field_name("parameters")?;
        let path = children(arguments)
            .enumerate()
            .find(|(index, arg)| {
                arg.child_by_field_name("name")
                    .map_or(*index == 0, |name| text(name, source) == Some("path"))
            })?
            .1;
        literal(argument(path)?, source)
    })();
    if let Some(route) = route {
        emitter.emit(node.byte_range(), AppCategory::Route, route, None, Explicit);
    }
}

fn laravel_route(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    let route = (|| {
        let scope = text(node.child_by_field_name("scope")?, source)?;
        if !matches!(
            scope.trim_start_matches('\\'),
            "Route" | "Illuminate\\Support\\Facades\\Route"
        ) {
            return None;
        }
        let method = match text(node.child_by_field_name("name")?, source)? {
            "get" => "GET",
            "post" => "POST",
            "put" => "PUT",
            "patch" => "PATCH",
            "delete" => "DELETE",
            _ => return None,
        };
        let args = node.child_by_field_name("arguments")?;
        let path = literal(argument(children(args).next()?)?, source)?;
        Some((path, method))
    })();
    if let Some((path, method)) = route {
        emitter.emit(
            node.byte_range(),
            AppCategory::Route,
            path,
            Some(method),
            Explicit,
        );
    }
}

fn binding(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    let registration = (|| {
        let receiver = node.child_by_field_name("object")?;
        if receiver.kind() != "member_access_expression"
            || text(receiver.child_by_field_name("object")?, source)? != "$this"
            || text(receiver.child_by_field_name("name")?, source)? != "app"
            || !matches!(
                text(node.child_by_field_name("name")?, source)?,
                "bind" | "singleton"
            )
        {
            return None;
        }
        let args = node.child_by_field_name("arguments")?;
        let mut arguments = children(args).filter_map(argument);
        let service = binding_name(arguments.next()?, source)?;
        let implementation = arguments.next().and_then(|arg| binding_name(arg, source));
        Some((service, implementation))
    })();
    if let Some((service, implementation)) = registration {
        emitter.emit(
            node.byte_range(),
            AppCategory::DiRegistration,
            service,
            implementation,
            Explicit,
        );
    }
}

pub(super) fn literal<'a>(node: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    if !matches!(node.kind(), "string" | "encapsed_string")
        || !children(node).all(|child| matches!(child.kind(), "string_content" | "escape_sequence"))
    {
        return None;
    }
    quoted(node, source)
}

pub(super) fn binding_name<'a>(node: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    if node.kind() == "class_constant_access_expression" {
        let mut parts = children(node);
        let class = parts.next()?;
        if matches!(class.kind(), "name" | "qualified_name" | "relative_name")
            && text(parts.next()?, source)?.eq_ignore_ascii_case("class")
        {
            return text(class, source);
        }
    }
    literal(node, source)
}
