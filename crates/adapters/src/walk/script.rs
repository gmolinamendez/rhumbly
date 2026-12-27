use crate::names;
use rhumbly_core::{
    Language,
    SymbolKind::{self, *},
};
use tree_sitter::Node;

pub(crate) fn declaration(
    language: Language,
    node: Node<'_>,
    owner: Option<SymbolKind>,
) -> Option<SymbolKind> {
    Some(match (language, node.kind()) {
        (Language::Python, "class_definition") => Class,
        (Language::Python, "function_definition") if owner == Some(Class) => Method,
        (Language::Python, "function_definition") => Function,
        (Language::Python, _) => return None,
        (_, "function_declaration" | "generator_function_declaration") => Function,
        (_, "class_declaration" | "abstract_class_declaration") => Class,
        (_, "interface_declaration") => Interface,
        (_, "type_alias_declaration") => TypeAlias,
        (_, "enum_declaration") => Enum,
        (_, "method_definition" | "method_signature" | "abstract_method_signature")
            if matches!(owner, Some(Class | Interface)) && class_member(node) =>
        {
            Method
        }
        (_, "public_field_definition" | "field_definition") if owner == Some(Class) => Field,
        (_, "variable_declarator") if top_level_arrow(node).is_some() => Function,
        _ => return None,
    })
}

fn class_member(node: Node<'_>) -> bool {
    node.parent()
        .is_some_and(|body| matches!(body.kind(), "class_body" | "interface_body"))
}

pub(crate) fn is_top_level_arrow(node: Node<'_>) -> bool {
    top_level_arrow(node).is_some()
}

fn top_level_arrow(node: Node<'_>) -> Option<Node<'_>> {
    let lexical = node
        .parent()
        .filter(|parent| parent.kind() == "lexical_declaration")?;
    let mut parent = lexical.parent()?;
    if parent.kind() == "export_statement" {
        parent = parent.parent()?;
    }
    (parent.kind() == "program" && node.child_by_field_name("name")?.kind() == "identifier")
        .then_some(())?;
    node.child_by_field_name("value")
        .filter(|value| value.kind() == "arrow_function")
}

pub(super) fn bases(language: Language, node: Node<'_>, mut offer: impl FnMut(Node<'_>)) {
    if language == Language::Python {
        if let Some(list) = node.child_by_field_name("superclasses") {
            for base in list
                .named_children(&mut list.walk())
                .filter(|base| !base.is_extra())
            {
                if base.kind() != "keyword_argument" {
                    offer(base);
                }
            }
        }
    } else if let Some(list) = names::child(node, "extends_type_clause") {
        for base in list.children_by_field_name("type", &mut list.walk()) {
            offer(base);
        }
    } else if let Some(heritage) = names::child(node, "class_heritage") {
        for entry in heritage
            .named_children(&mut heritage.walk())
            .filter(|entry| !entry.is_extra())
        {
            match entry.kind() {
                "extends_clause" => {
                    for base in entry.children_by_field_name("value", &mut entry.walk()) {
                        offer(base);
                    }
                }
                "implements_clause" => {
                    for base in entry
                        .named_children(&mut entry.walk())
                        .filter(|base| !base.is_extra())
                    {
                        offer(base);
                    }
                }
                _ => offer(entry),
            }
        }
    }
}

pub(crate) fn callable(node: Node<'_>) -> Node<'_> {
    if node.kind() == "variable_declarator" {
        node.child_by_field_name("value").unwrap_or(node)
    } else {
        node
    }
}

pub(crate) fn decorated(node: Node<'_>) -> Node<'_> {
    node.parent()
        .filter(|parent| parent.kind() == "decorated_definition")
        .unwrap_or(node)
}

#[cfg(test)]
mod tests {
    use crate::{ExtractLimits, extractor_for};
    use rhumbly_core::{ExtractionStatus, Language, SymbolKind};

    #[test]
    fn javascript_only_lifts_module_level_lexical_arrows() -> Result<(), crate::AdapterError> {
        let source = b"export let dispatch = item => item;\n
            function wrap() { const hidden = () => 0; }\n
            var legacy = () => 0;";
        let result =
            extractor_for(Language::JavaScript).extract(source, &ExtractLimits::default())?;
        assert_eq!(result.status, ExtractionStatus::Ok);
        let names: Vec<_> = result
            .symbols
            .iter()
            .map(|symbol| symbol.name.as_str())
            .collect();
        assert_eq!(names, ["dispatch", "wrap"]);
        assert_eq!(result.symbols[0].kind, SymbolKind::Function);
        assert_eq!(result.symbols[0].param_min, Some(1));
        assert_eq!(result.symbols[0].param_max, Some(1));
        Ok(())
    }
}
