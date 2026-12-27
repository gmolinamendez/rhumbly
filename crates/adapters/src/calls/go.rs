use super::Site;
use tree_sitter::Node;

pub(super) fn site(node: Node<'_>) -> Option<Site<'_>> {
    match node.kind() {
        "call_expression" => Some(
            node.child_by_field_name("function")
                .and_then(callee)
                .unwrap_or(Site::Unsupported),
        ),
        // The grammar parses F[T](x) as a conversion even when F is a function.
        // This spelling can also be an indexed callable, so it is name evidence only.
        "type_conversion_expression" => callee(
            node.child_by_field_name("type")
                .filter(|ty| ty.kind() == "generic_type")?
                .child_by_field_name("type")?,
        ),
        _ => None,
    }
}

fn callee(mut node: Node<'_>) -> Option<Site<'_>> {
    if node.kind() == "type_instantiation_expression" {
        node = node.child_by_field_name("type")?;
    }
    match node.kind() {
        "identifier" | "type_identifier" => Some(Site::Named(node, None)),
        "selector_expression" => Some(Site::Named(
            node.child_by_field_name("field")?,
            Some(node.child_by_field_name("operand")?),
        )),
        "qualified_type" => Some(Site::Named(
            node.child_by_field_name("name")?,
            Some(node.child_by_field_name("package")?),
        )),
        _ => None,
    }
}
