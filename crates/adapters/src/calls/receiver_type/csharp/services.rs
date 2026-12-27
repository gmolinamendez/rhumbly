use super::{Scan, TypeRef};
use tree_sitter::Node;

/// Type argument of a service lookup such as `provider.GetRequiredService<T>()`, which returns
/// a `T`. The method is recognized by name, like the framework's own extension methods.
pub(in crate::calls::receiver_type) fn looked_up<'tree>(
    scan: &mut Scan<'_, '_>,
    node: Node<'tree>,
) -> Option<Node<'tree>> {
    if node.kind() != "invocation_expression" || node.has_error() {
        return None;
    }
    let name = node
        .child_by_field_name("function")
        .filter(|function| function.kind() == "member_access_expression")?
        .child_by_field_name("name")
        .filter(|name| name.kind() == "generic_name")?;
    let method = scan.find_child(name, |child| child.kind() == "identifier")??;
    if !matches!(
        scan.text(method)?,
        "GetRequiredService" | "GetService" | "GetRequiredKeyedService" | "GetKeyedService"
    ) {
        return None;
    }
    let arguments = scan.find_child(name, |child| child.kind() == "type_argument_list")??;
    let service = scan.find_child(arguments, |_| true)??;
    scan.find_child(arguments, |child| child != service)?
        .is_none()
        .then_some(service)
}

pub(super) fn result<'source>(
    scan: &mut Scan<'source, '_>,
    node: Node<'_>,
) -> Option<TypeRef<'source>> {
    let service = looked_up(scan, node)?;
    scan.csharp_receiver_type(service)
}
