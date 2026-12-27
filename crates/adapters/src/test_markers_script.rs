use crate::names;
use tree_sitter::Node;

pub(super) fn python(source: &[u8], node: Node<'_>) -> bool {
    let definition = node.child_by_field_name("definition").unwrap_or(node);
    let name = definition
        .child_by_field_name("name")
        .and_then(|node| names::source_text(source, node));
    if matches!(definition.kind(), "function_definition")
        && name.is_some_and(|name| name.starts_with("test_"))
        || definition.kind() == "class_definition"
            && name.is_some_and(|name| name.starts_with("Test"))
    {
        return true;
    }
    node.kind() == "decorated_definition"
        && node.named_children(&mut node.walk()).any(|child| {
            if child.kind() != "decorator" {
                return false;
            }
            let Some(expression) = child
                .named_children(&mut child.walk())
                .find(|node| !node.is_extra())
            else {
                return false;
            };
            let marker = expression
                .child_by_field_name("function")
                .unwrap_or(expression);
            marker.kind() == "attribute"
                && marker
                    .child_by_field_name("object")
                    .and_then(|object| names::source_text(source, object))
                    == Some("pytest.mark")
        })
}

pub(super) fn javascript(source: &[u8], declaration: Node<'_>) -> bool {
    if declaration.kind() == "call_expression" {
        return test_call(source, declaration);
    }
    let mut ancestor = declaration.parent();
    for _ in 0..256 {
        let Some(node) = ancestor else { break };
        if node.kind() == "arguments" && node.parent().is_some_and(|call| test_call(source, call)) {
            return true;
        }
        ancestor = node.parent();
    }
    let mut cursor = declaration.walk();
    for _ in 0..4096 {
        let node = cursor.node();
        if test_call(source, node) {
            return true;
        }
        let nested = node != declaration
            && matches!(
                node.kind(),
                "function_declaration"
                    | "class_declaration"
                    | "method_definition"
                    | "generator_function_declaration"
            );
        if !nested && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.node() == declaration {
                return false;
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return false;
            }
        }
    }
    false
}

fn test_call(source: &[u8], node: Node<'_>) -> bool {
    node.kind() == "call_expression"
        && node.child_by_field_name("function").is_some_and(|callee| {
            callee.kind() == "identifier"
                && matches!(
                    names::source_text(source, callee),
                    Some("test" | "it" | "describe")
                )
        })
}
