use crate::names;
use rhumbly_core::{ExtractedSymbol, Language, SymbolKind};
use tree_sitter::Node;

pub(super) fn record_parameters(
    language: Language,
    source: &[u8],
    declaration: Node<'_>,
    symbol: &mut ExtractedSymbol,
) {
    if language == Language::CSharp
        && symbol.kind == SymbolKind::Method
        && symbol.extension_receiver.is_none()
        && extension_parameter(source, declaration).is_some()
    {
        return;
    }
    if let Some((min, max)) = parameters(language, source, declaration, symbol.kind) {
        symbol.param_min = Some(min);
        symbol.param_max = max;
    }
}

fn parameters(
    language: Language,
    source: &[u8],
    declaration: Node<'_>,
    kind: SymbolKind,
) -> Option<(u32, Option<u32>)> {
    if language == Language::Rust
        || !matches!(
            kind,
            SymbolKind::Method | SymbolKind::Function | SymbolKind::Constructor
        )
    {
        return None;
    }
    if language == Language::Go {
        return crate::arity_go::parameters(declaration);
    }
    if matches!(
        language,
        Language::TypeScript | Language::JavaScript | Language::Python
    ) {
        return crate::arity_script::parameters(language, source, declaration);
    }
    let list = declaration.child_by_field_name("parameters")?;
    if list.has_error() || language == Language::CSharp && csharp_parameters_unknown(source, list) {
        return None;
    }
    let mut required = 0;
    let mut total = 0;
    let mut variadic = false;
    let mut cursor = list.walk();
    for child in list.children(&mut cursor).filter(|child| !child.is_extra()) {
        match (language, child.kind()) {
            (Language::CSharp, "params") | (Language::Php, "variadic_parameter") => variadic = true,
            (Language::CSharp, "parameter") if !variadic => {
                total += 1;
                required += u32::from(
                    !child
                        .children(&mut child.walk())
                        .any(|part| part.kind() == "="),
                );
            }
            (Language::Php, "simple_parameter" | "property_promotion_parameter") if !variadic => {
                total += 1;
                required += u32::from(child.child_by_field_name("default_value").is_none());
            }
            (_, "parameter" | "simple_parameter" | "property_promotion_parameter") => return None,
            _ => {}
        }
    }
    Some((required, (!variadic).then_some(total)))
}

fn csharp_parameters_unknown(source: &[u8], list: Node<'_>) -> bool {
    let attribute = |node: Node<'_>| {
        matches!(
            node.kind(),
            "attribute_list" | "preproc_if_in_attribute_list"
        )
    };
    let mut cursor = list.walk();
    list.named_children(&mut cursor).any(|node| {
        // Attributes on params are flattened onto the list by the grammar.
        attribute(node)
            || node.kind() == "parameter"
                && (node
                    .child_by_field_name("name")
                    .and_then(|name| names::source_text(source, name))
                    == Some("__arglist")
                    || node.named_children(&mut node.walk()).any(attribute))
    })
}

pub(super) fn arguments(language: Language, call: Node<'_>, source: &[u8]) -> Option<u32> {
    let list = match language {
        Language::Rust => return None,
        Language::Go => return crate::arity_go::arguments(call),
        Language::TypeScript | Language::JavaScript | Language::Python => {
            return crate::arity_script::arguments(call);
        }
        Language::CSharp => call.child_by_field_name("arguments"),
        Language::Php => call
            .child_by_field_name("arguments")
            .or_else(|| names::child(call, "arguments")),
    };
    let Some(list) = list else {
        return (call.kind() == "object_creation_expression" && !call.has_error()).then_some(0);
    };
    if list.has_error() {
        return None;
    }
    let mut count = 0;
    let mut cursor = list.walk();
    for argument in list
        .named_children(&mut cursor)
        .filter(|child| !child.is_extra())
    {
        if argument.kind() != "argument" || unknown_argument(language, argument, source) {
            return None;
        }
        count += 1;
    }
    Some(count)
}

fn unknown_argument(language: Language, argument: Node<'_>, source: &[u8]) -> bool {
    match language {
        Language::CSharp => {
            // The grammar parses this keyword as an identifier or as an invocation.
            argument.child_by_field_name("name").is_some()
                || argument.named_children(&mut argument.walk()).any(|child| {
                    let name = child.child_by_field_name("function").unwrap_or(child);
                    name.kind() == "identifier"
                        && names::source_text(source, name) == Some("__arglist")
                })
        }
        Language::Php => argument
            .named_children(&mut argument.walk())
            .any(|child| matches!(child.kind(), "variadic_unpacking" | "argument_placeholder")),
        Language::Rust
        | Language::TypeScript
        | Language::JavaScript
        | Language::Python
        | Language::Go => false,
    }
}

pub(super) fn extension_parameter<'tree>(
    source: &[u8],
    method: Node<'tree>,
) -> Option<Node<'tree>> {
    let list = method.child_by_field_name("parameters")?;
    let mut cursor = list.walk();
    let first = list
        .named_children(&mut cursor)
        .find(|node| !node.is_extra())?;
    if first.kind() != "parameter" {
        return None;
    }
    let mut cursor = first.walk();
    if !first
        .named_children(&mut cursor)
        .any(|node| node.kind() == "modifier" && names::source_text(source, node) == Some("this"))
    {
        return None;
    }
    Some(first)
}
