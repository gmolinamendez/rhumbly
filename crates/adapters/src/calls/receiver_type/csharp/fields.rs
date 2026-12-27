use super::{Lexical, Scan, TypeRef, binding, names};
use rhumbly_core::PathHead;
use tree_sitter::Node;

pub(in crate::calls::receiver_type) fn type_owner(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "class_declaration" | "struct_declaration" | "record_declaration" | "interface_declaration"
    )
}

pub(super) fn static_head<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    name: &'source str,
) -> Option<PathHead<'source>> {
    let mut head = PathHead::Static(name);
    let mut current = receiver.parent();
    while let Some(node) = current {
        scan.visit()?;
        if type_owner(node) {
            let body = node.child_by_field_name("body");
            for child in node.children(&mut node.walk()) {
                if Some(child) == body {
                    break;
                }
                scan.visit()?;
                match child.kind() {
                    "parameter_list" if node.kind() == "record_declaration" => return None,
                    "base_list" => head = PathHead::Scoped(name),
                    "modifier" if scan.text(child) == Some("partial") => return None,
                    _ => {}
                }
            }
        }
        current = node.parent();
    }
    Some(head)
}

/// The type of a simple name bound by an enclosing type: a field, a property or a
/// primary-constructor parameter.
pub(super) fn type_member<'source, 'tree>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    name: &str,
) -> Option<Lexical<'source, 'tree>> {
    enclosing_binding(scan, receiver, name, |_| true)
}

/// The type of the member named in `this.name`. Only a record turns its primary-constructor
/// parameters into members.
pub(super) fn this_member<'source>(
    scan: &mut Scan<'source, '_>,
    access: Node<'_>,
    name: &str,
) -> Option<TypeRef<'source>> {
    let declares_parameters = |owner: Node<'_>| owner.kind() == "record_declaration";
    match enclosing_binding(scan, access, name, declares_parameters)? {
        Lexical::Typed(ty) => Some(ty),
        _ => None,
    }
}

fn enclosing_binding<'source, 'tree>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    name: &str,
    includes_parameters: impl Fn(Node<'_>) -> bool,
) -> Option<Lexical<'source, 'tree>> {
    let Some(owner) = scan.ancestor(receiver, type_owner) else {
        return Some(Lexical::Unbound);
    };
    let mut current = owner;
    loop {
        let parameter = if includes_parameters(current) {
            primary_parameter(scan, current, name)?
        } else {
            None
        };
        let member = body_member(scan, current, name)?;
        if let Some(declaration) = parameter.or(member) {
            // A parameter handed to the base constructor is often stored there under the same name,
            // and an inherited member wins over the parameter.
            if member.is_none() && passed_to_base(scan, current, name)? {
                return Some(Lexical::Unknown);
            }
            // An outer instance member can block a type spelling, but this scan does not
            // establish that the receiver can use the outer member's declared type.
            let ty = (current == owner)
                .then(|| agreed_type(scan, declaration, member))
                .flatten();
            return Some(ty.map_or(Lexical::Unknown, Lexical::Typed));
        }
        let Some(outer) = scan.ancestor(current, type_owner) else {
            return Some(Lexical::Unbound);
        };
        current = outer;
    }
}

/// A parameter and a member may share a name, and which one a use reaches depends on where it
/// is written. The type is known only when both spell the same one.
fn agreed_type<'source>(
    scan: &mut Scan<'source, '_>,
    declaration: Node<'_>,
    member: Option<Node<'_>>,
) -> Option<TypeRef<'source>> {
    let ty = scan.csharp_receiver_type(declaration.child_by_field_name("type")?)?;
    match member.filter(|member| *member != declaration) {
        Some(member) => scan
            .csharp_receiver_type(member.child_by_field_name("type")?)
            .filter(|other| *other == ty),
        None => Some(ty),
    }
}

fn primary_parameter<'tree>(
    scan: &mut Scan<'_, '_>,
    owner: Node<'tree>,
    name: &str,
) -> Option<Option<Node<'tree>>> {
    // The grammar does not give the primary-constructor parameter list a named field.
    let Some(parameters) = scan.find_child(owner, |node| node.kind() == "parameter_list")? else {
        return Some(None);
    };
    let source = scan.source;
    scan.find_child(parameters, |node| {
        node.child_by_field_name("name")
            .and_then(|name| names::source_text(source, name))
            .is_some_and(|candidate| binding(candidate, name))
    })
}

fn passed_to_base(scan: &mut Scan<'_, '_>, owner: Node<'_>, name: &str) -> Option<bool> {
    if owner.kind() == "record_declaration" {
        return Some(false);
    }
    let Some(bases) = scan.find_child(owner, |node| node.kind() == "base_list")? else {
        return Some(false);
    };
    let Some(arguments) = scan.find_child(bases, |node| node.kind() == "argument_list")? else {
        return Some(false);
    };
    let mut pending = vec![arguments];
    while let Some(node) = pending.pop() {
        scan.visit()?;
        if node.kind() == "identifier" && scan.text(node).is_some_and(|text| binding(text, name)) {
            return Some(true);
        }
        pending.extend(node.named_children(&mut node.walk()));
    }
    Some(false)
}

fn body_member<'tree>(
    scan: &mut Scan<'_, '_>,
    owner: Node<'tree>,
    name: &str,
) -> Option<Option<Node<'tree>>> {
    let Some(body) = owner.child_by_field_name("body") else {
        return Some(None);
    };
    let mut cursor = body.walk();
    for member in body.children(&mut cursor) {
        scan.visit()?;
        match member.kind() {
            "property_declaration" if scan.named(member, "name", name) => {
                return Some(Some(member));
            }
            "field_declaration" if let Some(declaration) = field_binding(scan, member, name)? => {
                return Some(Some(declaration));
            }
            _ => {}
        }
    }
    Some(None)
}

fn field_binding<'tree>(
    scan: &mut Scan<'_, '_>,
    field: Node<'tree>,
    name: &str,
) -> Option<Option<Node<'tree>>> {
    let Some(declaration) = scan.find_child(field, |node| node.kind() == "variable_declaration")?
    else {
        return Some(None);
    };
    let source = scan.source;
    let found = scan.find_child(declaration, |node| {
        node.kind() == "variable_declarator"
            && node
                .child_by_field_name("name")
                .and_then(|name| names::source_text(source, name))
                .is_some_and(|candidate| binding(candidate, name))
    })?;
    Some(found.map(|_| declaration))
}
