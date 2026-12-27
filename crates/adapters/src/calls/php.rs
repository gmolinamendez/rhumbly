use super::Site;
use crate::names;
use rhumbly_core::ReceiverKind;
use tree_sitter::Node;

pub(super) fn site<'tree>(node: Node<'tree>, source: &[u8]) -> Option<Site<'tree>> {
    let site = match node.kind() {
        "function_call_expression" => direct(node.child_by_field_name("function"), Some(source)),
        "member_call_expression" | "nullsafe_member_call_expression" => method(node, "object"),
        "scoped_call_expression" => method(node, "scope"),
        "object_creation_expression" => {
            let mut cursor = node.walk();
            let class = node
                .named_children(&mut cursor)
                .find(|child| !child.is_extra());
            if class.is_some_and(|child| child.kind() == "anonymous_class") {
                return Some(Site::Unsupported);
            }
            direct(class, None)
        }
        _ => return None,
    };
    let placeholder = node
        .child_by_field_name("arguments")
        .and_then(|arguments| names::child(arguments, "variadic_placeholder"));
    Some(if placeholder.is_none() {
        site
    } else {
        Site::Unsupported
    })
}

fn direct<'tree>(callee: Option<Node<'tree>>, function_source: Option<&[u8]>) -> Site<'tree> {
    let Some(callee) = callee else {
        return Site::Invalid;
    };
    let (name, receiver) = match callee.kind() {
        "name" => (callee, None),
        "qualified_name" | "relative_name" => {
            let Some(name) = names::child(callee, "name") else {
                return Site::Invalid;
            };
            let qualifier = if callee.kind() == "relative_name" {
                Some(callee)
            } else {
                names::child(callee, "namespace_name")
            };
            (name, qualifier)
        }
        _ => return Site::Dynamic,
    };
    if function_source.is_some_and(|source| {
        receiver.is_none()
            && names::source_text(source, name).is_some_and(|name| {
                name.eq_ignore_ascii_case("call_user_func")
                    || name.eq_ignore_ascii_case("call_user_func_array")
            })
    }) {
        return Site::Dynamic;
    }
    Site::Named(name, receiver)
}

fn method<'tree>(node: Node<'tree>, receiver_field: &str) -> Site<'tree> {
    match (
        node.child_by_field_name("name"),
        node.child_by_field_name(receiver_field),
    ) {
        (Some(name), Some(receiver)) if literal_member_name(name) => {
            Site::Named(name, Some(receiver))
        }
        (Some(_), Some(_)) => Site::Dynamic,
        _ => Site::Invalid,
    }
}

pub(super) fn literal_member_name(name: Node<'_>) -> bool {
    if name.kind() != "name" || name.named_child_count() > 0 {
        return false;
    }
    let mut previous = name.prev_sibling();
    while let Some(node) = previous {
        if !node.is_extra() {
            return node.kind() != "{";
        }
        previous = node.prev_sibling();
    }
    true
}

pub(super) fn qualifier(
    source: &[u8],
    receiver: Node<'_>,
    exclude_terminal: bool,
) -> Option<(ReceiverKind, Option<String>)> {
    if receiver.has_error() {
        return None;
    }
    let mut qualifier = None;
    if receiver.kind() == "relative_name" {
        names::append_segment(&mut qualifier, "namespace")?;
    }
    if let Some(namespace) = if receiver.kind() == "namespace_name" {
        Some(receiver)
    } else {
        names::child(receiver, "namespace_name")
    } {
        let mut cursor = namespace.walk();
        for name in namespace
            .named_children(&mut cursor)
            .filter(|child| !child.is_extra())
        {
            names::append_segment(&mut qualifier, names::source_text(source, name)?)?;
        }
    }
    if receiver.kind() != "namespace_name" && !exclude_terminal {
        let name = names::child(receiver, "name")?;
        names::append_segment(&mut qualifier, names::source_text(source, name)?)?;
    }
    // `namespace\f()` names the current namespace, not a qualifier to match.
    if receiver.kind() == "relative_name" && qualifier.as_deref() == Some("namespace") {
        return Some((ReceiverKind::SelfLike, None));
    }
    Some((ReceiverKind::Path, qualifier))
}
