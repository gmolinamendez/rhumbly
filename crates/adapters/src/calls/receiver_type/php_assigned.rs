//! Value type of an untyped PHP property assigned once in its constructor.
//!
//! `$this->clock = $clock` or `$this->clock = new Clock` as a direct statement of `__construct`
//! supplies `clock`'s value type. Any other write, a trait `use`, or a type the usual value-type
//! rules reject leaves the property untyped.

use crate::names;
use tree_sitter::Node;

/// Nodes all constructor-property walks of one file may visit together.
pub(super) const NODE_ALLOWANCE: usize = 1_000_000;

/// The type node to sanitize, when this property has exactly one qualifying assignment.
pub(super) fn type_node<'tree>(
    source: &[u8],
    declaration: Node<'tree>,
    name: &str,
    remaining: &mut usize,
) -> Option<Node<'tree>> {
    if declared_default(source, declaration, name) {
        return None;
    }
    let class = class_of(declaration)?;
    let body = class.child_by_field_name("body")?;
    if uses_trait(body) {
        return None;
    }
    let constructor = constructor(body, source)?;
    let constructor_body = constructor.child_by_field_name("body")?;
    let mut writes = Vec::new();
    walk(body, remaining, &mut |node| {
        if property_write(source, node, name) {
            writes.push(node);
        }
    })?;
    if writes.len() != 1 {
        return None;
    }
    assigned_type(source, constructor, constructor_body, writes[0])
}

fn declared_default(source: &[u8], declaration: Node<'_>, name: &str) -> bool {
    let variable = format!("${name}");
    let mut cursor = declaration.walk();
    declaration.named_children(&mut cursor).any(|element| {
        element.kind() == "property_element"
            && element.child_by_field_name("default_value").is_some()
            && element
                .child_by_field_name("name")
                .and_then(|name| names::source_text(source, name))
                == Some(variable.as_str())
    })
}

fn class_of(declaration: Node<'_>) -> Option<Node<'_>> {
    let body = declaration.parent()?;
    if body.kind() != "declaration_list" {
        return None;
    }
    let class = body.parent()?;
    matches!(class.kind(), "class_declaration" | "anonymous_class").then_some(class)
}

fn uses_trait(body: Node<'_>) -> bool {
    let mut cursor = body.walk();
    body.named_children(&mut cursor)
        .any(|child| child.kind() == "use_declaration")
}

fn constructor<'tree>(body: Node<'tree>, source: &[u8]) -> Option<Node<'tree>> {
    let mut found = None;
    let mut cursor = body.walk();
    for child in body.named_children(&mut cursor) {
        if child.kind() != "method_declaration" {
            continue;
        }
        let Some(name) = child.child_by_field_name("name") else {
            continue;
        };
        let Some(text) = names::source_text(source, name) else {
            continue;
        };
        if !text.eq_ignore_ascii_case("__construct") {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(child);
    }
    found
}

fn assigned_type<'tree>(
    source: &[u8],
    constructor: Node<'tree>,
    constructor_body: Node<'_>,
    write: Node<'tree>,
) -> Option<Node<'tree>> {
    if write.kind() != "assignment_expression" || !plain_statement(write, constructor_body) {
        return None;
    }
    rhs_type(
        source,
        constructor,
        unwrap(write.child_by_field_name("right")?),
    )
}

fn plain_statement(write: Node<'_>, constructor_body: Node<'_>) -> bool {
    write.parent().is_some_and(|statement| {
        statement.kind() == "expression_statement" && statement.parent() == Some(constructor_body)
    })
}

fn rhs_type<'tree>(
    source: &[u8],
    constructor: Node<'tree>,
    right: Node<'tree>,
) -> Option<Node<'tree>> {
    match right.kind() {
        "object_creation_expression" => creation_name(right),
        "variable_name" => parameter_type(source, constructor, names::source_text(source, right)?),
        _ => None,
    }
}

fn creation_name(creation: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = creation.walk();
    creation
        .named_children(&mut cursor)
        .find(|child| matches!(child.kind(), "name" | "qualified_name" | "relative_name"))
}

fn parameter_type<'tree>(
    source: &[u8],
    constructor: Node<'tree>,
    variable: &str,
) -> Option<Node<'tree>> {
    let list = constructor.child_by_field_name("parameters")?;
    let mut cursor = list.walk();
    for parameter in list.named_children(&mut cursor) {
        let Some(name) = names::php_parameter_name(parameter) else {
            continue;
        };
        if names::source_text(source, name) == Some(variable) {
            return parameter.child_by_field_name("type");
        }
    }
    None
}

/// `$this->name` on the left of an assignment, including compound and by-reference forms.
fn property_write(source: &[u8], node: Node<'_>, name: &str) -> bool {
    if !matches!(
        node.kind(),
        "assignment_expression"
            | "augmented_assignment_expression"
            | "reference_assignment_expression"
    ) {
        return false;
    }
    let Some(left) = node.child_by_field_name("left") else {
        return false;
    };
    if left.kind() != "member_access_expression" {
        return false;
    }
    let Some(object) = left.child_by_field_name("object") else {
        return false;
    };
    let Some(member) = left.child_by_field_name("name") else {
        return false;
    };
    names::source_text(source, object) == Some("$this")
        && member.kind() == "name"
        && names::source_text(source, member) == Some(name)
}

fn unwrap(mut node: Node<'_>) -> Node<'_> {
    while node.kind() == "parenthesized_expression" {
        let mut cursor = node.walk();
        let Some(inner) = node.named_children(&mut cursor).next() else {
            break;
        };
        node = inner;
    }
    node
}

fn walk<'tree>(
    node: Node<'tree>,
    remaining: &mut usize,
    visit: &mut impl FnMut(Node<'tree>),
) -> Option<()> {
    *remaining = remaining.checked_sub(1)?;
    if matches!(
        node.kind(),
        "class_declaration"
            | "anonymous_class"
            | "trait_declaration"
            | "enum_declaration"
            | "interface_declaration"
    ) {
        return Some(());
    }
    visit(node);
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return Some(());
    }
    loop {
        walk(cursor.node(), remaining, visit)?;
        if !cursor.goto_next_sibling() {
            return Some(());
        }
    }
}
