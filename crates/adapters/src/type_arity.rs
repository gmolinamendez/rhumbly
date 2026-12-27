//! Generic arity of C# type declarations.

use rhumbly_core::{ExtractedSymbol, Language, MAX_TYPE_ARITY, SymbolKind};
use tree_sitter::Node;

/// Number of type parameters a declaration introduces itself. A nested type inside `Outer<T>`
/// counts its own parameters only. None when the parameter list is damaged.
pub(crate) fn declared(declaration: Node<'_>) -> Option<u8> {
    let mut cursor = declaration.walk();
    let Some(list) = declaration
        .children(&mut cursor)
        .find(|child| child.kind() == "type_parameter_list")
    else {
        return Some(0);
    };
    if list.has_error() {
        return None;
    }
    let count = list
        .named_children(&mut list.walk())
        .filter(|child| child.kind() == "type_parameter")
        .count();
    u8::try_from(count)
        .ok()
        .filter(|&count| count <= MAX_TYPE_ARITY)
}

/// Only C# type declarations carry a generic arity.
pub(crate) fn record(language: Language, node: Node<'_>, symbol: &mut ExtractedSymbol) {
    if language == Language::CSharp && SymbolKind::CSHARP_TYPE_DECLARATIONS.contains(&symbol.kind) {
        symbol.type_arity = declared(node).map(u32::from);
    }
}
