use crate::{
    calls::script::{parameter_name, python_instance_parameter},
    walk::script::callable,
};
use rhumbly_core::Language;
use tree_sitter::Node;

pub(super) fn parameters(
    language: Language,
    source: &[u8],
    declaration: Node<'_>,
) -> Option<(u32, Option<u32>)> {
    let function = callable(declaration);
    let Some(list) = function.child_by_field_name("parameters") else {
        return function
            .child_by_field_name("parameter")
            .map(|_| (1, Some(1)));
    };
    if list.has_error() {
        return None;
    }
    let implicit = (language == Language::Python)
        .then(|| python_instance_parameter(source, function))
        .flatten();
    let mut required = 0;
    let mut total = 0;
    let mut variadic = false;
    for parameter in list
        .named_children(&mut list.walk())
        .filter(|node| !node.is_extra())
    {
        if matches!(
            parameter.kind(),
            "positional_separator" | "keyword_separator"
        ) || implicit.is_some() && parameter_name(parameter) == implicit
        {
            continue;
        }
        if rest(parameter) {
            variadic = true;
            continue;
        }
        total += 1;
        required += u32::from(
            !matches!(
                parameter.kind(),
                "optional_parameter"
                    | "default_parameter"
                    | "typed_default_parameter"
                    | "assignment_pattern"
            ) && parameter.child_by_field_name("value").is_none(),
        );
    }
    Some((required, (!variadic).then_some(total)))
}

fn rest(node: Node<'_>) -> bool {
    let splat = |node: Node<'_>| {
        matches!(
            node.kind(),
            "rest_pattern" | "list_splat_pattern" | "dictionary_splat_pattern"
        )
    };
    splat(node) || node.named_children(&mut node.walk()).any(splat)
}

pub(super) fn arguments(call: Node<'_>) -> Option<u32> {
    let Some(list) = call.child_by_field_name("arguments") else {
        return (call.kind() == "new_expression" && !call.has_error()).then_some(0);
    };
    if list.kind() != "arguments" && list.kind() != "argument_list" || list.has_error() {
        return None;
    }
    let mut count = 0;
    for argument in list
        .named_children(&mut list.walk())
        .filter(|node| !node.is_extra())
    {
        if matches!(
            argument.kind(),
            "spread_element" | "list_splat" | "dictionary_splat" | "keyword_argument"
        ) {
            return None;
        }
        count += 1;
    }
    Some(count)
}
