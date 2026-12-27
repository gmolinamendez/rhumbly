use super::{Scan, binding, binding_target, binding_type, callable, parameter_name, straight_line};
use crate::calls::script::{python_instance_parameter, python_self};
use rhumbly_core::Language;
use tree_sitter::Node;

pub(super) fn python<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
) -> Option<&'source str> {
    let object = receiver.child_by_field_name("object")?;
    if scan.text(object) != Some("self") || !python_self(scan.source, object) {
        return None;
    }
    let name = scan.text(receiver.child_by_field_name("attribute")?)?;
    let method = scan.ancestor(receiver, |node| node.kind() == "function_definition")?;
    let original = python_instance_parameter(scan.source, method)?;
    let bound = binding(scan, object)??;
    (parameter_name(bound) == Some(original)).then_some(())?;
    let constructor = python_constructor(scan, method)?;
    if method != constructor {
        let body = method.child_by_field_name("body")?;
        if member_write(scan, body, receiver.start_byte(), "self", "attribute", name)?.is_some() {
            return None;
        }
    }
    let body = constructor.child_by_field_name("body")?;
    let instance = scan.text(python_instance_parameter(scan.source, constructor)?)?;
    let position = if constructor == method {
        receiver.start_byte()
    } else {
        body.end_byte()
    };
    let bound = unique_write(scan, body, position, instance, "attribute", name)?;
    straight_line(bound, body, Language::Python).then_some(())?;
    if let Some(hint) = binding_type(scan, bound, false) {
        return Some(hint);
    }
    let value = bound.child_by_field_name("right")?;
    let parameter = binding(scan, value)??;
    binding_type(scan, parameter, false)
}

fn python_constructor<'tree>(scan: &mut Scan<'_, '_>, method: Node<'tree>) -> Option<Node<'tree>> {
    let class_body = crate::walk::script::decorated(method).parent()?;
    let mut constructor = None;
    for child in class_body.named_children(&mut class_body.walk()) {
        scan.visit()?;
        let child = child.child_by_field_name("definition").unwrap_or(child);
        if child.kind() == "function_definition"
            && scan.named(child, "name", "__init__")
            && constructor.replace(child).is_some()
        {
            return None;
        }
    }
    constructor
}

pub(super) fn javascript<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
) -> Option<&'source str> {
    if receiver.child_by_field_name("object")?.kind() != "this" {
        return None;
    }
    let name = scan.text(receiver.child_by_field_name("property")?)?;
    let method = scan.ancestor(receiver, callable)?;
    if method.kind() != "method_definition" || has_token(scan, method, "static")? {
        return None;
    }
    let body = method.child_by_field_name("body")?;
    if member_write(scan, body, receiver.start_byte(), "this", "property", name)?.is_some() {
        return None;
    }
    let (field, constructor) = javascript_declarations(scan, method, name)?;
    if let Some(field) = field {
        if field.child_by_field_name("type").is_none()
            && let Some(body) = constructor.and_then(|ctor| ctor.child_by_field_name("body"))
            && member_write(scan, body, body.end_byte(), "this", "property", name)?.is_some()
        {
            return None;
        }
        return binding_type(scan, field, false);
    }
    let constructor = constructor?;
    if let Some(hint) = parameter_property(scan, constructor, name) {
        return Some(hint);
    }
    let body = constructor.child_by_field_name("body")?;
    let bound = unique_write(scan, body, body.end_byte(), "this", "property", name)?;
    straight_line(bound, body, scan.language).then_some(())?;
    binding_type(scan, bound, false)
}

fn javascript_declarations<'tree>(
    scan: &mut Scan<'_, '_>,
    method: Node<'tree>,
    name: &str,
) -> Option<(Option<Node<'tree>>, Option<Node<'tree>>)> {
    let class = method.parent().filter(|node| node.kind() == "class_body")?;
    let mut field = None;
    let mut constructor = None;
    for child in class.named_children(&mut class.walk()) {
        scan.visit()?;
        if child.kind() == "method_definition" && scan.named(child, "name", "constructor") {
            if constructor.replace(child).is_some() {
                return None;
            }
        } else if matches!(child.kind(), "field_definition" | "public_field_definition")
            && (scan.named(child, "name", name) || scan.named(child, "property", name))
            && !has_token(scan, child, "static")?
            && field.replace(child).is_some()
        {
            return None;
        }
    }
    Some((field, constructor))
}

fn parameter_property<'source>(
    scan: &mut Scan<'source, '_>,
    constructor: Node<'_>,
    name: &str,
) -> Option<&'source str> {
    let params = constructor.child_by_field_name("parameters")?;
    let source = scan.source;
    let parameter = scan.find_child(params, |param| {
        parameter_name(param).and_then(|node| node.utf8_text(source).ok()) == Some(name)
    })??;
    let readonly = has_token(scan, parameter, "readonly")?;
    let accessibility =
        scan.find_child(parameter, |node| node.kind() == "accessibility_modifier")?;
    if !readonly && accessibility.is_none() {
        return None;
    }
    binding_type(scan, parameter, false)
}

fn has_token(scan: &mut Scan<'_, '_>, node: Node<'_>, token: &str) -> Option<bool> {
    for child in node.children(&mut node.walk()) {
        scan.visit()?;
        if child.kind() == token {
            return Some(true);
        }
    }
    Some(false)
}

fn member_write<'tree>(
    scan: &mut Scan<'_, '_>,
    body: Node<'tree>,
    position: usize,
    object: &str,
    field: &str,
    name: &str,
) -> Option<Option<Node<'tree>>> {
    scan.earlier(
        body,
        position,
        |node, _| callable(node),
        |scan, node| writes_member(scan, node, object, field, name),
    )
}

fn unique_write<'tree>(
    scan: &mut Scan<'_, '_>,
    body: Node<'tree>,
    position: usize,
    object: &str,
    field: &str,
    name: &str,
) -> Option<Node<'tree>> {
    let writes = scan.all_earlier(
        body,
        position,
        |node, _| callable(node),
        |scan, node| writes_member(scan, node, object, field, name),
        2,
    )?;
    let [write] = writes.as_slice() else {
        return None;
    };
    Some(*write)
}

fn writes_member(
    scan: &Scan<'_, '_>,
    node: Node<'_>,
    object: &str,
    field: &str,
    name: &str,
) -> bool {
    binding_target(node).is_some_and(|target| {
        matches!(target.kind(), "attribute" | "member_expression")
            && scan.named(target, "object", object)
            && scan.named(target, field, name)
    })
}
