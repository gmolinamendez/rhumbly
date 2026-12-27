use tree_sitter::Node;

pub(super) fn parameters(declaration: Node<'_>) -> Option<(u32, Option<u32>)> {
    let list = declaration.child_by_field_name("parameters")?;
    if list.has_error() {
        return None;
    }
    let mut count = 0;
    let mut variadic = false;
    for parameter in list
        .named_children(&mut list.walk())
        .filter(|node| !node.is_extra())
    {
        match parameter.kind() {
            "parameter_declaration" if !variadic => {
                count += u32::try_from(
                    parameter
                        .children_by_field_name("name", &mut parameter.walk())
                        .count()
                        .max(1),
                )
                .ok()?;
            }
            "variadic_parameter_declaration" if !variadic => variadic = true,
            _ => return None,
        }
    }
    Some((count, (!variadic).then_some(count)))
}

pub(super) fn arguments(call: Node<'_>) -> Option<u32> {
    if call.kind() == "type_conversion_expression" {
        let operand = call.child_by_field_name("operand")?;
        return (!call.has_error() && operand.kind() != "call_expression").then_some(1);
    }
    let list = call.child_by_field_name("arguments")?;
    if list.has_error() {
        return None;
    }
    let mut cursor = list.walk();
    let mut arguments = list
        .named_children(&mut cursor)
        .filter(|node| !node.is_extra())
        .peekable();
    let Some(first) = arguments.next() else {
        return Some(0);
    };
    // A sole function call can expand a multi-value result.
    if first.kind() == "variadic_argument"
        || first.kind() == "call_expression" && arguments.peek().is_none()
    {
        return None;
    }
    let mut count = 1;
    for argument in arguments {
        if argument.kind() == "variadic_argument" {
            return None;
        }
        count += 1;
    }
    Some(count)
}
