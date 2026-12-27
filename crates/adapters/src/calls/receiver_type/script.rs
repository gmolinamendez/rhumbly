use super::Scan;

mod fields;
use crate::{calls::script::parameter_name, names};
use rhumbly_core::Language;
use tree_sitter::Node;

pub(super) fn infer<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
) -> Option<&'source str> {
    let receiver = scan.unwrap_receiver(receiver)?;
    if receiver.kind() == "member_expression" {
        return fields::javascript(scan, receiver);
    }
    if receiver.kind() == "attribute" && scan.language == Language::Python {
        return fields::python(scan, receiver);
    }
    if let Some(ty) = constructor(scan.language, receiver) {
        return scan.type_name(ty);
    }
    if receiver.kind() == "await_expression" && scan.language == Language::TypeScript {
        let expression = scan.find_child(receiver, |_| true)??;
        return awaited(scan, expression);
    }
    let bound = binding(scan, receiver)??;
    binding_type(scan, bound, false)
}

fn binding_type<'source>(
    scan: &mut Scan<'source, '_>,
    bound: Node<'_>,
    unwrap: bool,
) -> Option<&'source str> {
    if let Some(annotation) = bound.child_by_field_name("type") {
        return if unwrap {
            let result = promise_result(scan, annotation)?;
            scan.type_name(result)
        } else {
            scan.type_name(annotation)
        };
    }
    if unwrap {
        return None;
    }
    let value = bound
        .child_by_field_name("value")
        .or_else(|| bound.child_by_field_name("right"))?;
    if scan.language == Language::TypeScript && value.kind() == "await_expression" {
        let expression = scan.find_child(value, |_| true)??;
        return awaited(scan, expression);
    }
    scan.type_name(constructor(scan.language, value)?)
}

fn constructor(language: Language, node: Node<'_>) -> Option<Node<'_>> {
    match (language, node.kind()) {
        (Language::TypeScript | Language::JavaScript, "new_expression") => {
            node.child_by_field_name("constructor")
        }
        // A call is only a constructor candidate. The shared resolver still needs
        // an indexed type with this name before it can use the hint.
        (Language::Python, "call") => node
            .child_by_field_name("function")
            .filter(|callee| matches!(callee.kind(), "identifier" | "attribute")),
        _ => None,
    }
}

fn binding<'tree>(scan: &mut Scan<'_, '_>, identifier: Node<'tree>) -> Option<Option<Node<'tree>>> {
    if identifier.kind() != "identifier" {
        return None;
    }
    let name = scan.text(identifier)?;
    let owner = scan.ancestor(identifier, |node| {
        callable(node) || matches!(node.kind(), "program" | "module")
    })?;
    let body = if callable(owner) {
        owner.child_by_field_name("body")?
    } else {
        owner
    };
    let matches = scan.all_earlier(
        body,
        identifier.start_byte(),
        |node, _| callable(node),
        |scan, node| binding_target(node).is_some_and(|target| contains_name(scan, target, name)),
        2,
    )?;
    match matches.as_slice() {
        [] => {
            if let Some(parameter) = owner.child_by_field_name("parameter")
                && scan.text(parameter) == Some(name)
            {
                return Some(Some(parameter));
            }
            let Some(parameters) = owner.child_by_field_name("parameters") else {
                return Some(None);
            };
            let source = scan.source;
            scan.find_child(parameters, |parameter| {
                parameter_name(parameter).and_then(|name| names::source_text(source, name))
                    == Some(name)
            })
        }
        [bound] => {
            let target = binding_target(*bound)?;
            (target.kind() == "identifier"
                && scan.text(target) == Some(name)
                && straight_line(*bound, body, scan.language))
            .then_some(Some(*bound))
        }
        _ => None,
    }
}

fn callable(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "function_declaration"
            | "generator_function_declaration"
            | "function_expression"
            | "generator_function"
            | "arrow_function"
            | "method_definition"
            | "function_definition"
            | "lambda"
            | "class"
            | "class_declaration"
            | "abstract_class_declaration"
            | "class_definition"
    )
}

fn binding_target(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "variable_declarator" => node.child_by_field_name("name"),
        "assignment"
        | "assignment_expression"
        | "augmented_assignment"
        | "augmented_assignment_expression"
        | "for_statement"
        | "for_in_statement" => node.child_by_field_name("left"),
        "update_expression" => node.child_by_field_name("argument"),
        _ => None,
    }
}

fn contains_name(scan: &Scan<'_, '_>, target: Node<'_>, name: &str) -> bool {
    if target.kind() == "identifier" {
        return scan.text(target) == Some(name);
    }
    matches!(
        target.kind(),
        "array_pattern" | "object_pattern" | "pattern_list" | "tuple_pattern" | "list_pattern"
    ) && scan.text(target).is_some_and(|text| {
        text.split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$')
            .any(|part| part == name)
    })
}

fn straight_line(node: Node<'_>, body: Node<'_>, language: Language) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let wrapper = match language {
        Language::Python => parent.kind() == "expression_statement",
        _ => matches!(
            parent.kind(),
            "lexical_declaration" | "variable_declaration" | "expression_statement"
        ),
    };
    parent == body || wrapper && parent.parent() == Some(body)
}

fn awaited<'source>(scan: &mut Scan<'source, '_>, expression: Node<'_>) -> Option<&'source str> {
    let expression = scan.unwrap_receiver(expression)?;
    if expression.kind() == "identifier" {
        let bound = binding(scan, expression)??;
        return binding_type(scan, bound, true);
    }
    if expression.kind() != "call_expression" {
        return None;
    }
    let function = expression
        .child_by_field_name("function")
        .filter(|node| node.kind() == "identifier")?;
    let name = scan.text(function)?;
    // Only a unique written module-level function return annotation supplies this hint.
    // A local binding, including an untyped parameter, shadows that declaration.
    if binding(scan, function)?.is_some() {
        return None;
    }
    let root = scan.ancestor(expression, |node| node.kind() == "program")?;
    let mut found = None;
    for child in root.named_children(&mut root.walk()) {
        scan.visit()?;
        let child = if child.kind() == "export_statement" {
            child.child_by_field_name("declaration").unwrap_or(child)
        } else {
            child
        };
        if child.kind() == "function_declaration" && scan.named(child, "name", name) {
            if found.is_some() {
                return None;
            }
            found = Some(child);
        }
    }
    let result = promise_result(scan, found?.child_by_field_name("return_type")?)?;
    scan.type_name(result)
}

fn promise_result<'tree>(scan: &mut Scan<'_, '_>, mut node: Node<'tree>) -> Option<Node<'tree>> {
    if node.kind() == "type_annotation" {
        node = scan.find_child(node, |_| true)??;
    }
    if node.kind() != "generic_type" || !scan.named(node, "name", "Promise") {
        return None;
    }
    let args = node.child_by_field_name("type_arguments")?;
    let mut cursor = args.walk();
    let mut types = args
        .named_children(&mut cursor)
        .filter(|node| !node.is_extra());
    let result = types.next()?;
    types.next().is_none().then_some(result)
}
