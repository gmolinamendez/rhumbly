//! Methods that take a route builder.

use super::super::{child, children, text};
use super::groups;
use crate::application::routes::{Base, Builder, BuilderMethod, BuilderParameter, MAX_NAME_BYTES};
use rhumbly_core::Language;
use std::time::Instant;
use tree_sitter::{Node, Tree};

/// None when the file could not be read before the deadline.
pub(super) fn parse(source: &[u8], deadline: Instant) -> Option<Tree> {
    let now = Instant::now();
    let timeout = deadline.saturating_duration_since(now);
    crate::parse(Language::CSharp, source, now, timeout).ok()
}

pub(crate) fn methods(source: &[u8], deadline: Instant) -> Option<Vec<BuilderMethod>> {
    let tree = parse(source, deadline)?;
    let mut found = Vec::new();
    for node in groups::walk(tree.root_node()) {
        if is_method(node) {
            found.extend(builder_methods(node, source, deadline)?);
        }
    }
    Some(found)
}

pub(super) fn is_method(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "method_declaration" | "local_function_statement"
    )
}

pub(super) fn is_type(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "class_declaration" | "struct_declaration" | "record_declaration" | "interface_declaration"
    )
}

pub(super) fn named<'a>(node: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    text(node.child_by_field_name("name")?, source)
}

pub(super) fn ancestors(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    std::iter::successors(node.parent(), |node| node.parent())
}

pub(super) fn has_modifier(node: Node<'_>, source: &[u8], modifier: &str) -> bool {
    children(node).any(|child| child.kind() == "modifier" && text(child, source) == Some(modifier))
}

/// The identity of a method's parameter. Local functions have no owner.
pub(super) fn parameter(method: Node<'_>, index: usize, source: &[u8]) -> Option<BuilderParameter> {
    let owner = if method.kind() == "method_declaration" {
        Some(named(ancestors(method).find(|node| is_type(*node))?, source)?.to_owned())
    } else {
        None
    };
    Some(BuilderParameter {
        owner,
        method: named(method, source)?.to_owned(),
        index,
    })
}

/// Builder parameters read from one method. More make the file unreadable.
const MAX_BUILDER_PARAMETERS: usize = 16;
/// Returned builders read from one method. More make the file unreadable.
const MAX_RETURNS: usize = 256;

/// None when the deadline passed or a cap was exceeded.
fn builder_methods(
    method: Node<'_>,
    source: &[u8],
    deadline: Instant,
) -> Option<Vec<BuilderMethod>> {
    let Some(parameters) = method.child_by_field_name("parameters") else {
        return Some(Vec::new());
    };
    let accepted: Vec<_> = children(parameters)
        .enumerate()
        .filter_map(|(index, declared)| Some((index, groups::accepted_type(declared, source)?)))
        .collect();
    if accepted.is_empty() {
        return Some(Vec::new());
    }
    if accepted.len() > MAX_BUILDER_PARAMETERS {
        return None;
    }
    let too_long =
        |node: Node<'_>| named(node, source).is_some_and(|name| name.len() > MAX_NAME_BYTES);
    if too_long(method) || ancestors(method).any(|node| is_type(node) && too_long(node)) {
        return None;
    }
    let returned = returned_builders(method, source, deadline)?;
    let siblings = method.parent();
    let overloaded = siblings.is_some_and(|scope| {
        children(scope)
            .filter(|other| *other != method && is_method(*other))
            .any(|other| named(other, source) == named(method, source))
    });
    let is_private = !["public", "internal", "protected"]
        .iter()
        .any(|modifier| has_modifier(method, source, modifier));
    let owner = ancestors(method).find(|node| is_type(*node));
    let local = method.kind() == "local_function_statement";
    let owned = |check: &dyn Fn(Node<'_>) -> bool| owner.is_some_and(check);
    let file_private = local
        || is_private
            && owned(&|owner| {
                owner.kind() != "interface_declaration" && !has_modifier(owner, source, "partial")
            });
    let extension = children(parameters)
        .next()
        .is_some_and(|first| has_modifier(first, source, "this"));
    let is_static = has_modifier(method, source, "static");
    let dispatched = !is_static
        && !local
        && owned(&|owner| {
            owner.kind() == "interface_declaration"
                || child(owner, "base_list").is_some()
                || has_modifier(owner, source, "partial")
                || has_modifier(method, source, "override")
        });
    let methods = accepted.into_iter().filter_map(|(index, ty)| {
        let parameter = parameter(method, index, source)?;
        Some(BuilderMethod {
            extension,
            is_static,
            sealed_owner: owned(&|owner| has_modifier(owner, source, "static")),
            file_private,
            dispatched,
            overloaded,
            group_only: ty == "RouteGroupBuilder",
            returns_parameter: returned
                .as_deref()
                .and_then(|returned| returns_parameter(returned, &parameter, ty)),
            parameter,
        })
    });
    Some(methods.collect())
}

/// The builders a method returns. The inner option is None when it returns anything else, the
/// outer one when the deadline passed or there are too many.
fn returned_builders(
    method: Node<'_>,
    source: &[u8],
    deadline: Instant,
) -> Option<Option<Vec<Builder>>> {
    let Some(body) = method.child_by_field_name("body") else {
        return Some(None);
    };
    let arrow = body.kind() == "arrow_expression_clause";
    let mut found = Vec::new();
    for node in groups::walk(body) {
        if Instant::now() >= deadline {
            return None;
        }
        if arrow || node.kind() == "return_statement" {
            let value = children(node).next();
            let Some(builder) = value.and_then(|value| groups::builder(value, source)) else {
                return Some(None);
            };
            if found.len() == MAX_RETURNS {
                return None;
            }
            found.push(builder);
        }
        if arrow {
            break;
        }
    }
    Some((!found.is_empty()).then_some(found))
}

/// The extension calls chained on the returned parameter, when that is all the method returns.
fn returns_parameter(
    returned: &[Builder],
    parameter: &BuilderParameter,
    ty: &str,
) -> Option<Vec<String>> {
    let mut through = Vec::new();
    for builder in returned {
        let same = match &builder.base {
            Base::Application => ty == "WebApplication",
            Base::Parameter {
                parameter: base, ..
            } => base == parameter,
        };
        if !same || builder.grouped {
            return None;
        }
        through.extend(builder.through.iter().cloned());
    }
    Some(through)
}
