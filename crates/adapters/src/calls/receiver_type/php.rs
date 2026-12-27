use super::{Scan, locals, php_container, shadow};
use tree_sitter::Node;

pub(super) fn infer<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
) -> Option<&'source str> {
    match receiver.kind() {
        "object_creation_expression"
        | "function_call_expression"
        | "member_call_expression"
        | "scoped_call_expression" => created_type(scan, receiver),
        "variable_name" => variable_type(scan, receiver),
        "member_access_expression" | "nullsafe_member_access_expression"
            if scan.named(receiver, "object", "$this") =>
        {
            let name = receiver.child_by_field_name("name")?;
            if name.kind() != "name" || name.prev_sibling().is_some_and(|node| node.kind() == "{") {
                return None;
            }
            property_type(scan, receiver, scan.text(name)?)
        }
        _ => None,
    }
}

/// The type in `if ($x instanceof T)` when `$x` has no declared type and no earlier assignment.
///
/// `$this` is excluded. The condition must be that check alone, and the call must sit in the
/// branch body. A missing definer on `T` must not drop name matches: the value may be a subclass.
pub(super) fn instanceof_hint<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
) -> Option<&'source str> {
    if receiver.kind() != "variable_name" {
        return None;
    }
    let name = scan.text(receiver)?;
    if name == "$this" {
        return None;
    }
    let owner = scan.ancestor(receiver, member)?;
    if scan
        .parameter(owner, "name", name)?
        .is_some_and(|parameter| parameter.child_by_field_name("type").is_some())
    {
        return None;
    }
    let body = owner.child_by_field_name("body")?;
    if !scan
        .all_earlier(
            body,
            receiver.start_byte(),
            |node, _| member(node),
            |scan, node| assigns(scan, node, name) || shadow::rebinds(scan, node, name),
            1,
        )?
        .is_empty()
    {
        return None;
    }
    checked_type(scan, receiver, name)
}

/// Whether an enclosing `if ($x instanceof T)` names a type for the variable, even if the
/// variable is also assigned in the function.
pub(super) fn is_checked(scan: &mut Scan<'_, '_>, receiver: Node<'_>) -> bool {
    receiver.kind() == "variable_name"
        && scan
            .text(receiver)
            .is_some_and(|name| checked_type(scan, receiver, name).is_some())
}

fn checked_type<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    name: &str,
) -> Option<&'source str> {
    let mut current = receiver;
    while let Some(parent) = current.parent() {
        scan.visit()?;
        if member(parent) {
            return None;
        }
        if matches!(parent.kind(), "if_statement" | "else_if_clause")
            && parent
                .child_by_field_name("body")
                .is_some_and(|body| contains(body, receiver))
            && let Some(hint) = instanceof_name(scan, parent, name)?
        {
            return Some(hint);
        }
        current = parent;
    }
    None
}

fn instanceof_name<'source>(
    scan: &mut Scan<'source, '_>,
    statement: Node<'_>,
    variable: &str,
) -> Option<Option<&'source str>> {
    let condition = unwrap_expression(scan, statement.child_by_field_name("condition")?)?;
    if condition.kind() != "binary_expression" {
        return Some(None);
    }
    let operator = condition.child_by_field_name("operator")?;
    if !scan.text(operator)?.eq_ignore_ascii_case("instanceof") {
        return Some(None);
    }
    let left = unwrap_expression(scan, condition.child_by_field_name("left")?)?;
    if left.kind() != "variable_name" || scan.text(left)? != variable {
        return Some(None);
    }
    Some(scan.type_name(condition.child_by_field_name("right")?))
}

fn unwrap_expression<'tree>(scan: &mut Scan<'_, '_>, mut node: Node<'tree>) -> Option<Node<'tree>> {
    while node.kind() == "parenthesized_expression" {
        node = scan.find_child(node, |_| true)??;
    }
    Some(node)
}

fn contains(outer: Node<'_>, inner: Node<'_>) -> bool {
    outer.start_byte() <= inner.start_byte() && inner.end_byte() <= outer.end_byte()
}

pub(super) fn member(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "method_declaration" | "function_definition" | "anonymous_function" | "arrow_function"
    )
}

/// Assignments to one variable that the scan will weigh together.
const MAX_ASSIGNMENTS: usize = 64;

fn assigns(scan: &Scan<'_, '_>, node: Node<'_>, name: &str) -> bool {
    node.kind() == "assignment_expression" && scan.named(node, "left", name)
}

/// The declared parameter type and every earlier `$x = new T` or `$x = app(T::class)` must name
/// one type. A branch
/// that assigns another type, or any binding the scan does not model, leaves no hint.
fn variable_type<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
) -> Option<&'source str> {
    let name = scan.text(receiver)?;
    let owner = scan.ancestor(receiver, member)?;
    let mut hint = None;
    let mut typed_parameter = false;
    if let Some(parameter) = scan.parameter(owner, "name", name)?
        && let Some(declared) = parameter.child_by_field_name("type")
    {
        hint = Some(scan.type_name(declared)?);
        typed_parameter = true;
    }
    let body = owner.child_by_field_name("body")?;
    if !locals::php_scope_is_static(scan, body)? {
        return None;
    }
    let earlier = scan.all_earlier(
        body,
        receiver.start_byte(),
        |node, _| member(node) || node.kind() == "anonymous_class",
        |scan, node| assigns(scan, node, name) || shadow::rebinds(scan, node, name),
        MAX_ASSIGNMENTS + 1,
    )?;
    if earlier.len() > MAX_ASSIGNMENTS {
        return None;
    }
    // A bare `$x` passed as an argument after the type is established may be rebound by a
    // by-reference parameter.
    let since = if typed_parameter {
        0
    } else {
        earlier.first().map_or(0, |node| node.start_byte())
    };
    for node in earlier {
        if !assigns(scan, node, name) {
            return None;
        }
        let assigned = created_type(scan, node.child_by_field_name("right")?)?;
        if hint.is_some_and(|known| !known.eq_ignore_ascii_case(assigned)) {
            return None;
        }
        hint.get_or_insert(assigned);
    }
    if hint.is_some()
        && locals::php_argument_between(scan, body, name, (since, receiver.start_byte()))?
    {
        return None;
    }
    hint
}

/// The class of `new T` or of a container call for `T::class`.
fn created_type<'source>(scan: &mut Scan<'source, '_>, node: Node<'_>) -> Option<&'source str> {
    if node.kind() != "object_creation_expression" {
        let class = php_container::class(scan, node)?;
        return scan.type_name(class);
    }
    let name = scan.find_child(node, |_| true)??;
    matches!(name.kind(), "name" | "qualified_name" | "relative_name")
        .then(|| scan.type_name(name))?
}

fn property_type<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    name: &str,
) -> Option<&'source str> {
    let owner = scan.ancestor(receiver, |node| {
        matches!(
            node.kind(),
            "class_declaration" | "anonymous_class" | "trait_declaration"
        )
    })?;
    let body = owner.child_by_field_name("body")?;
    let variable = format!("${name}");
    let source = scan.source;
    let mut cursor = body.walk();
    for member in body.children(&mut cursor) {
        scan.visit()?;
        let declaration = match member.kind() {
            "property_declaration" => {
                if scan
                    .find_child(member, |node| {
                        node.kind() == "property_element"
                            && node
                                .child_by_field_name("name")
                                .and_then(|name| crate::names::source_text(source, name))
                                == Some(&variable)
                    })?
                    .is_none()
                {
                    continue;
                }
                member
            }
            "method_declaration"
                if member
                    .child_by_field_name("name")
                    .and_then(|name| scan.text(name))
                    .is_some_and(|name| name.eq_ignore_ascii_case("__construct")) =>
            {
                let Some(parameter) = scan.parameter(member, "name", &variable)? else {
                    continue;
                };
                if parameter.kind() != "property_promotion_parameter" {
                    continue;
                }
                parameter
            }
            _ => continue,
        };
        return scan.type_name(declaration.child_by_field_name("type")?);
    }
    None
}
