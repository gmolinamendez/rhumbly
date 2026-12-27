use crate::Language;
use rhumbly_core::SymbolKind::{self, *};
use tree_sitter::Node;

pub(super) fn tree_sitter_language(language: Language, tsx: bool) -> tree_sitter::Language {
    match language {
        Language::Rust => tree_sitter_rust::LANGUAGE.into(),
        Language::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
        Language::Php => tree_sitter_php::LANGUAGE_PHP.into(),
        Language::TypeScript if tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Language::Go => tree_sitter_go::LANGUAGE.into(),
        Language::Python => tree_sitter_python::LANGUAGE.into(),
    }
}

pub(super) fn declaration(
    language: Language,
    node: Node<'_>,
    owner: Option<SymbolKind>,
) -> Option<SymbolKind> {
    match language {
        Language::Rust => match node.kind() {
            "mod_item" => Some(Module),
            "struct_item" => Some(Struct),
            "enum_item" => Some(Enum),
            "union_item" => Some(Union),
            "trait_item" => Some(Trait),
            "impl_item" => Some(Impl),
            "field_declaration" if matches!(owner, Some(Struct | Union)) => Some(Field),
            "function_item" if matches!(owner, Some(Impl | Trait)) => Some(Method),
            "function_item" => Some(Function),
            "function_signature_item" if owner == Some(Trait) => Some(Method),
            "const_item" => Some(Constant),
            "static_item" => Some(Static),
            "type_item" | "associated_type" => Some(TypeAlias),
            "macro_definition" => Some(Macro),
            _ => None,
        },
        Language::CSharp if owner == Some(Record) && record_parameter(node) => Some(Property),
        Language::CSharp => csharp_declaration(node.kind()),
        Language::Php => php_declaration(node.kind()),
        Language::Go => crate::walk::go::declaration(node),
        Language::TypeScript | Language::JavaScript | Language::Python => {
            crate::walk::script::declaration(language, node, owner)
        }
    }
}

fn record_parameter(node: Node<'_>) -> bool {
    let Some(list) = node
        .parent()
        .filter(|parent| parent.kind() == "parameter_list")
    else {
        return false;
    };
    // The grammar uses record_declaration for both record classes and record structs.
    // It flattens `params` into fields on the list instead of emitting a parameter node.
    list.parent()
        .is_some_and(|owner| owner.kind() == "record_declaration")
        && (node.kind() == "parameter"
            || node.kind() == "identifier" && list.child_by_field_name("name") == Some(node))
}

fn csharp_declaration(node: &str) -> Option<SymbolKind> {
    Some(match node {
        "namespace_declaration" | "file_scoped_namespace_declaration" => Namespace,
        "class_declaration" => Class,
        "struct_declaration" => Struct,
        "record_declaration" => Record,
        "interface_declaration" => Interface,
        "enum_declaration" => Enum,
        "delegate_declaration" => Delegate,
        "method_declaration" => Method,
        "local_function_statement" => Function,
        "constructor_declaration" => Constructor,
        "property_declaration" | "indexer_declaration" => Property,
        "field_declaration" => Field,
        "event_declaration" | "event_field_declaration" => Event,
        _ => return None,
    })
}

fn php_declaration(node: &str) -> Option<SymbolKind> {
    Some(match node {
        "namespace_definition" => Namespace,
        "class_declaration" => Class,
        "interface_declaration" => Interface,
        "trait_declaration" => Trait,
        "enum_declaration" => Enum,
        "function_definition" => Function,
        "method_declaration" => Method,
        "property_declaration" | "property_promotion_parameter" => Property,
        "const_declaration" => Constant,
        _ => return None,
    })
}

/// A file-scoped namespace changes the owner of later siblings. A PHP braced
/// or anonymous namespace ends any preceding unbraced namespace.
pub(super) fn namespace_boundary(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "file_scoped_namespace_declaration" | "namespace_definition"
    )
}

pub(super) fn file_scoped(node: Node<'_>) -> bool {
    namespace_boundary(node) && node.child_by_field_name("body").is_none()
}
