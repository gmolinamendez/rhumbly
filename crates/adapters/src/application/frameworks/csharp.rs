use super::{argument, child, children, quoted, text};
use crate::application::{
    AppCategory, AppExtraction, AppLimits, Emitter,
    routes::{Base, RouteGroup, RouteLinks, join},
};
use rhumbly_core::Certainty::{Explicit, Inferred, Unresolved};
use tree_sitter::Node;

pub(crate) mod groups;
pub(crate) mod links;
pub(crate) mod uses;

pub(super) fn visit(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    match node.kind() {
        "attribute" => route_attribute(node, source, emitter),
        "invocation_expression" => invocation(node, source, emitter),
        _ => {}
    }
}

/// Joins the group prefixes that this file alone settles.
pub(super) fn settle_within_file(source: &[u8], limits: AppLimits, extraction: &mut AppExtraction) {
    if extraction.facts.iter().all(|fact| fact.group.is_none()) {
        return;
    }
    let timeout = limits.timeout.min(AppLimits::default().timeout);
    let mut links = RouteLinks::within_file(source, timeout);
    for fact in &mut extraction.facts {
        links.settle(0, fact);
    }
}

fn route_attribute(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    let Some((template, verb)) = attribute(node, source) else {
        return;
    };
    emitter.emit(
        node.byte_range(),
        AppCategory::Route,
        template,
        verb,
        Explicit,
    );
    if template.starts_with('/') || template.starts_with("~/") {
        return;
    }
    let Some(controller) = node
        .parent()
        .and_then(|list| list.parent())
        .filter(|method| method.kind() == "method_declaration")
        .and_then(|method| method.parent()?.parent())
        .filter(|class| class.kind() == "class_declaration")
    else {
        return;
    };
    let attributes = children(controller)
        .take_while(|child| matches!(child.kind(), "attribute_list" | "modifier"))
        .filter(|child| child.kind() == "attribute_list")
        .flat_map(children);
    for prefix_attr in attributes {
        if !emitter.running() {
            return;
        }
        if let Some((prefix, None)) = attribute(prefix_attr, source)
            && !prefix.is_empty()
        {
            let combined = if template.is_empty() {
                prefix.to_owned()
            } else {
                format!("{}/{}", prefix.trim_end_matches('/'), template)
            };
            // Enclose both attributed declarations in the evidence span.
            emitter.emit(
                prefix_attr.start_byte()..node.end_byte(),
                AppCategory::Route,
                &combined,
                verb,
                Inferred,
            );
        }
    }
}

fn attribute<'a>(node: Node<'_>, source: &'a [u8]) -> Option<(&'a str, Option<&'static str>)> {
    if node.kind() != "attribute" {
        return None;
    }
    let qualified = text(node.child_by_field_name("name")?, source)?;
    let name = qualified.rsplit('.').next()?;
    let verb = match name.strip_suffix("Attribute").unwrap_or(name) {
        "Route" => None,
        "HttpGet" => Some("GET"),
        "HttpPost" => Some("POST"),
        "HttpPut" => Some("PUT"),
        "HttpDelete" => Some("DELETE"),
        "HttpPatch" => Some("PATCH"),
        _ => return None,
    };
    let args = child(node, "attribute_argument_list").and_then(|list| {
        children(list).find(|arg| {
            arg.child_by_field_name("name").is_none_or(|name| {
                text(name, source) == Some("template")
                    && name
                        .next_sibling()
                        .is_some_and(|punctuation| punctuation.kind() == ":")
            })
        })
    });
    match args {
        Some(arg) => Some((literal(argument(arg)?, source)?, verb)),
        None if verb.is_some() => Some(("", verb)),
        None => None,
    }
}

fn invocation(node: Node<'_>, source: &[u8], emitter: &mut Emitter) {
    let Some(function) = node
        .child_by_field_name("function")
        .filter(|function| function.kind() == "member_access_expression")
    else {
        return;
    };
    let Some(method) = function.child_by_field_name("name") else {
        return;
    };
    let Some(name) = text(child(method, "identifier").unwrap_or(method), source) else {
        return;
    };
    let Some(arguments) = node.child_by_field_name("arguments") else {
        return;
    };
    if name == "MapMethods" || map_verb(name).is_some() {
        route_invocation(node, function, arguments, name, source, emitter);
    } else if matches!(name, "AddScoped" | "AddSingleton" | "AddTransient") {
        registration(node, method, arguments, source, emitter);
    } else if name.starts_with("Use")
        && function
            .child_by_field_name("expression")
            .is_some_and(|receiver| builder(receiver, source))
    {
        emitter.emit(
            node.byte_range(),
            AppCategory::Middleware,
            name,
            None,
            Explicit,
        );
    }
}

fn route_invocation(
    node: Node<'_>,
    function: Node<'_>,
    arguments: Node<'_>,
    method: &str,
    source: &[u8],
    emitter: &mut Emitter,
) {
    let mut args = children(arguments);
    let Some(route) = args
        .next()
        .and_then(argument)
        .and_then(|arg| literal(arg, source))
    else {
        return;
    };
    let builder = function
        .child_by_field_name("expression")
        .and_then(|receiver| groups::builder(receiver, source));
    let range = builder.as_ref().map_or(node.byte_range(), |builder| {
        builder.span.start.min(node.start_byte())..builder.span.end.max(node.end_byte())
    });
    let name = function.child_by_field_name("name").unwrap_or(node);
    emitter.anchor = Some(name.start_byte());
    let mut emit = |verb| match &builder {
        Some(builder)
            if builder.through.is_empty() && matches!(builder.base, Base::Application) =>
        {
            let (name, range, certainty) = if builder.grouped {
                (join(&builder.prefix, route), range.clone(), Inferred)
            } else {
                (route.to_owned(), node.byte_range(), Explicit)
            };
            emitter.emit(range, AppCategory::Route, &name, Some(verb), certainty);
        }
        Some(builder) => {
            let group = RouteGroup {
                builder: builder.clone(),
                literal: route.to_owned(),
            };
            emitter.emit_grouped_route(range.clone(), verb, Box::new(group));
        }
        // The literal is only the last part of a URL whose group prefix is unknown.
        None => emitter.emit(
            node.byte_range(),
            AppCategory::Route,
            route,
            Some(verb),
            Unresolved,
        ),
    };
    if let Some(verb) = map_verb(method) {
        emit(verb);
    } else if let Some(verbs) = args
        .next()
        .and_then(argument)
        .and_then(|arg| literal_methods(arg, source))
    {
        for verb in verbs {
            emit(verb);
        }
    }
    emitter.anchor = None;
}

fn literal_methods<'a>(node: Node<'_>, source: &'a [u8]) -> Option<Vec<&'a str>> {
    match node.kind() {
        "array_creation_expression" | "implicit_array_creation_expression" => Some(
            children(child(node, "initializer_expression")?)
                .filter_map(|element| literal(element, source))
                .collect(),
        ),
        "collection_expression" => Some(
            children(node)
                .filter_map(|element| {
                    literal(
                        children(child(element, "expression_element")?).next()?,
                        source,
                    )
                })
                .collect(),
        ),
        _ => None,
    }
}

fn registration(
    node: Node<'_>,
    method: Node<'_>,
    arguments: Node<'_>,
    source: &[u8],
    emitter: &mut Emitter,
) {
    let mut types = child(method, "type_argument_list")
        .into_iter()
        .flat_map(children)
        .chain(
            children(arguments)
                .filter_map(argument)
                .take_while(|arg| arg.kind() == "typeof_expression")
                .filter_map(|arg| arg.child_by_field_name("type")),
        );
    if let Some(service) = types.next().and_then(|node| text(node, source)) {
        let implementation = types.next().and_then(|node| text(node, source));
        emitter.emit(
            node.byte_range(),
            AppCategory::DiRegistration,
            service,
            implementation,
            Explicit,
        );
    }
}

fn map_verb(name: &str) -> Option<&'static str> {
    Some(match name {
        "MapGet" => "GET",
        "MapPost" => "POST",
        "MapPut" => "PUT",
        "MapDelete" => "DELETE",
        "MapPatch" => "PATCH",
        _ => return None,
    })
}

fn builder(receiver: Node<'_>, source: &[u8]) -> bool {
    if receiver.kind() != "identifier" {
        return false;
    }
    let Some(name) = text(receiver, source) else {
        return false;
    };
    if name == "app" {
        return true;
    }
    let mut ancestor = receiver.parent();
    while let Some(scope) = ancestor {
        if let Some(parameters) = scope.child_by_field_name("parameters")
            && let Some(parameter) = children(parameters).find(|parameter| {
                parameter
                    .child_by_field_name("name")
                    .and_then(|node| text(node, source))
                    == Some(name)
            })
        {
            return parameter
                .child_by_field_name("type")
                .and_then(|node| text(node, source))
                .and_then(|name| name.rsplit('.').next())
                == Some("IApplicationBuilder");
        }
        ancestor = scope.parent();
    }
    false
}

fn literal<'a>(node: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    match node.kind() {
        "string_literal" => quoted(node, source),
        "verbatim_string_literal" => text(node, source)?.strip_prefix("@\"")?.strip_suffix('"'),
        "raw_string_literal" => text(child(node, "raw_string_content")?, source),
        _ => None,
    }
}
