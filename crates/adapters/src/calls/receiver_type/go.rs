use super::{Scan, outside};
use crate::walk::go::{GoTypeName, go_type_name};
use rhumbly_core::MAX_PATH_MEMBERS;
use tree_sitter::Node;

pub(super) fn infer<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
) -> Option<GoTypeName<'source>> {
    let mut receiver = receiver;
    let mut members = Vec::new();
    loop {
        scan.visit()?;
        receiver = scan.unwrap_receiver(receiver)?;
        if receiver.kind() != "selector_expression" {
            break;
        }
        if members.len() == MAX_PATH_MEMBERS {
            return None;
        }
        members.push(scan.text(receiver.child_by_field_name("field")?)?);
        receiver = receiver.child_by_field_name("operand")?;
    }
    let mut hint = binding_type(scan, receiver)?;
    if !members.is_empty() {
        let root = scan.ancestor(receiver, |node| node.kind() == "source_file")?;
        for member in members.into_iter().rev() {
            let GoTypeName::Local(owner) = hint else {
                return None;
            };
            hint = field_type(scan, root, owner, member)?;
        }
    }
    Some(hint)
}

fn field_type<'source>(
    scan: &mut Scan<'source, '_>,
    root: Node<'_>,
    owner: &str,
    member: &str,
) -> Option<GoTypeName<'source>> {
    let candidates = scan.all_earlier(
        root,
        root.end_byte(),
        |node, _| node.kind() != "type_declaration",
        |scan, node| node.kind() == "type_spec" && scan.named(node, "name", owner),
        2,
    )?;
    let [owner] = candidates.as_slice() else {
        return None;
    };
    let ty = owner
        .child_by_field_name("type")
        .filter(|node| node.kind() == "struct_type")?;
    let list = scan.find_child(ty, |node| node.kind() == "field_declaration_list")??;
    let mut matched = None;
    for field in list.named_children(&mut list.walk()) {
        scan.visit()?;
        if field.kind() == "field_declaration"
            && named(scan, field, member)
            && matched.replace(field).is_some()
        {
            return None;
        }
    }
    go_type_name(scan.source, matched?.child_by_field_name("type")?)
}

fn binding_type<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
) -> Option<GoTypeName<'source>> {
    if receiver.kind() != "identifier" {
        return literal_type(scan, receiver);
    }
    let name = scan.text(receiver)?;
    let member = scan.ancestor(receiver, |node| {
        matches!(
            node.kind(),
            "function_declaration" | "method_declaration" | "func_literal"
        )
    })?;
    let body = member.child_by_field_name("body")?;
    reject_type_switch_binding(scan, receiver, member, name)?;
    let binding = scan.earlier(body, receiver.start_byte(), skip, |scan, node| {
        match node.kind() {
            "var_spec" | "const_spec" | "type_spec" | "type_alias" => named(scan, node, name),
            "short_var_declaration" | "range_clause" | "receive_statement" => {
                includes_name(scan, node.child_by_field_name("left"), name)
            }
            _ => false,
        }
    })?;
    if let Some(binding) = binding {
        return local_type(scan, binding);
    }
    if let Some(parameter) = parameter(scan, member, name)? {
        return go_type_name(scan.source, parameter.child_by_field_name("type")?);
    }
    if member.kind() == "func_literal" {
        return None;
    }
    let root = scan.ancestor(member, |node| node.kind() == "source_file")?;
    let declaration = scan.earlier(
        root,
        root.end_byte(),
        |node, _| {
            !matches!(
                node.kind(),
                "var_declaration" | "var_spec_list" | "var_spec"
            )
        },
        |scan, node| node.kind() == "var_spec" && named(scan, node, name),
    )??;
    local_type(scan, declaration)
}

fn reject_type_switch_binding(
    scan: &mut Scan<'_, '_>,
    receiver: Node<'_>,
    member: Node<'_>,
    name: &str,
) -> Option<()> {
    let mut ancestor = receiver.parent();
    while let Some(node) = ancestor.filter(|node| *node != member) {
        scan.visit()?;
        if node.kind() == "type_switch_statement"
            && includes_name(scan, node.child_by_field_name("alias"), name)
        {
            return None;
        }
        ancestor = node.parent();
    }
    Some(())
}

fn parameter<'tree>(
    scan: &mut Scan<'_, '_>,
    member: Node<'tree>,
    name: &str,
) -> Option<Option<Node<'tree>>> {
    for field in ["parameters", "receiver", "result"] {
        if let Some(list) = member
            .child_by_field_name(field)
            .filter(|node| node.kind() == "parameter_list")
        {
            for parameter in list.named_children(&mut list.walk()) {
                scan.visit()?;
                for identifier in parameter.children_by_field_name("name", &mut parameter.walk()) {
                    scan.visit()?;
                    if scan.text(identifier) == Some(name) {
                        return Some(Some(parameter));
                    }
                }
            }
        }
    }
    Some(None)
}

fn skip(node: Node<'_>, position: usize) -> bool {
    node.kind() == "func_literal"
        || outside(node, position)
            && matches!(
                node.kind(),
                "block"
                    | "if_statement"
                    | "for_statement"
                    | "expression_switch_statement"
                    | "type_switch_statement"
                    | "select_statement"
                    | "communication_case"
                    | "expression_case"
                    | "type_case"
                    | "default_case"
            )
}

fn named(scan: &Scan<'_, '_>, node: Node<'_>, name: &str) -> bool {
    node.children_by_field_name("name", &mut node.walk())
        .any(|identifier| scan.text(identifier) == Some(name))
}

fn includes_name(scan: &Scan<'_, '_>, list: Option<Node<'_>>, name: &str) -> bool {
    list.is_some_and(|list| {
        if list.kind() == "identifier" {
            return scan.text(list) == Some(name);
        }
        list.named_children(&mut list.walk()).any(|identifier| {
            identifier.kind() == "identifier" && scan.text(identifier) == Some(name)
        })
    })
}

fn local_type<'source>(
    scan: &mut Scan<'source, '_>,
    binding: Node<'_>,
) -> Option<GoTypeName<'source>> {
    match binding.kind() {
        "var_spec" => {
            if let Some(ty) = binding.child_by_field_name("type") {
                return go_type_name(scan.source, ty);
            }
            let value = single_child(scan, binding.child_by_field_name("value")?)?;
            literal_type(scan, value)
        }
        "short_var_declaration" => {
            let left = binding.child_by_field_name("left")?;
            let right = binding.child_by_field_name("right")?;
            // Multi-name := can reassign an existing binding in the same scope.
            single_child(scan, left)?;
            let value = single_child(scan, right)?;
            literal_type(scan, value)
        }
        _ => None,
    }
}

fn single_child<'tree>(scan: &mut Scan<'_, '_>, list: Node<'tree>) -> Option<Node<'tree>> {
    let mut cursor = list.walk();
    let mut single = None;
    for child in list.named_children(&mut cursor) {
        scan.visit()?;
        if !child.is_extra() && single.replace(child).is_some() {
            return None;
        }
    }
    single
}

fn literal_type<'source>(
    scan: &mut Scan<'source, '_>,
    mut node: Node<'_>,
) -> Option<GoTypeName<'source>> {
    node = scan.unwrap_receiver(node)?;
    if node.kind() == "unary_expression" && node.child_by_field_name("operator")?.kind() == "&" {
        node = scan.unwrap_receiver(node.child_by_field_name("operand")?)?;
    }
    if node.kind() != "composite_literal" {
        return None;
    }
    go_type_name(scan.source, node.child_by_field_name("type")?)
}
