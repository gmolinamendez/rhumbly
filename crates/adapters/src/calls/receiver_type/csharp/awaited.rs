use super::super::{Scan, type_name::TypeRef};
use tree_sitter::Node;

/// The written result of a Task<T> or ValueTask<T> spelling. Custom awaiter patterns and
/// non-generic tasks supply no result type.
pub(in crate::calls::receiver_type) fn result_node<'tree>(
    scan: &mut Scan<'_, '_>,
    mut ty: Node<'tree>,
) -> Option<Node<'tree>> {
    if ty.kind() == "nullable_type" {
        ty = ty.child_by_field_name("type")?;
    }
    if ty.kind() == "qualified_name" {
        let qualifier = ty.child_by_field_name("qualifier")?;
        if !matches!(
            scan.text(qualifier)?,
            "System.Threading.Tasks" | "global::System.Threading.Tasks"
        ) {
            return None;
        }
        ty = ty.child_by_field_name("name")?;
    } else if !scan.allow_short_tasks {
        return None;
    }
    if ty.kind() != "generic_name" || ty.has_error() {
        return None;
    }
    let name = scan.find_child(ty, |node| node.kind() == "identifier")??;
    if !matches!(scan.text(name)?, "Task" | "ValueTask") {
        return None;
    }
    let arguments = scan.find_child(ty, |node| node.kind() == "type_argument_list")??;
    let result = scan.find_child(arguments, |_| true)??;
    scan.find_child(arguments, |node| node != result)?
        .is_none()
        .then_some(result)
}

pub(super) fn result<'source>(
    scan: &mut Scan<'source, '_>,
    ty: Node<'_>,
) -> Option<TypeRef<'source>> {
    let result = result_node(scan, ty)?;
    let ty = scan.type_ref(result)?;
    rhumbly_core::valid_value_type(ty.name).then_some(ty)
}
