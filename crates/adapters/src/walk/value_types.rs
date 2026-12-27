use crate::names;
use rhumbly_core::{Language, SymbolKind};
use tree_sitter::Node;

pub(super) fn declared_type(
    language: Language,
    node: Node<'_>,
    kind: SymbolKind,
) -> Option<Node<'_>> {
    let field = match (language, kind) {
        (Language::CSharp, SymbolKind::Field) => {
            return names::child(node, "variable_declaration")?.child_by_field_name("type");
        }
        (Language::CSharp, SymbolKind::Property) if node.kind() == "identifier" => {
            return node.parent()?.child_by_field_name("type");
        }
        (Language::CSharp, SymbolKind::Method) => "returns",
        (
            Language::Php | Language::Python | Language::TypeScript,
            SymbolKind::Method | SymbolKind::Function,
        ) => "return_type",
        (Language::TypeScript, SymbolKind::Field) => "type",
        (Language::CSharp, SymbolKind::Function | SymbolKind::Property)
        | (Language::Php, SymbolKind::Property | SymbolKind::Constant) => "type",
        _ => return None,
    };
    super::script::callable(node).child_by_field_name(field)
}
