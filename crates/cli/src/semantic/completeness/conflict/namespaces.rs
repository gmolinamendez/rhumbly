//! Which declarations of one container cannot share a name.

use rhumbly_core::{ExtractedSymbol, Language, SymbolKind};

const TYPES: u8 = 1;
const VALUES: u8 = 2;
const METHODS: u8 = 4;
const PROPERTIES: u8 = 8;
const CONSTANTS: u8 = 16;
const MACROS: u8 = 32;

/// Whether renaming a declaration of kind `renamed` to `name` meets `existing`.
pub(super) fn collide(
    language: Language,
    renamed: SymbolKind,
    existing: &ExtractedSymbol,
    name: &str,
) -> bool {
    let shared = namespaces(language, renamed) & namespaces(language, existing.kind);
    let folds = language == Language::Php && shared & (TYPES | VALUES | METHODS) != 0;
    shared != 0 && (existing.name == name || folds && existing.name.eq_ignore_ascii_case(name))
}

fn namespaces(language: Language, kind: SymbolKind) -> u8 {
    match language {
        Language::Php => match kind {
            SymbolKind::Method | SymbolKind::Constructor => METHODS,
            SymbolKind::Property | SymbolKind::Field => PROPERTIES,
            SymbolKind::Constant => CONSTANTS,
            SymbolKind::Function => VALUES,
            _ => TYPES,
        },
        Language::TypeScript => match kind {
            SymbolKind::Interface | SymbolKind::TypeAlias => TYPES,
            SymbolKind::Class | SymbolKind::Enum | SymbolKind::Namespace => TYPES | VALUES,
            _ => VALUES,
        },
        Language::Rust => match kind {
            SymbolKind::Function
            | SymbolKind::Method
            | SymbolKind::Constant
            | SymbolKind::Static => VALUES,
            SymbolKind::Field => PROPERTIES,
            SymbolKind::Macro => MACROS,
            _ => TYPES,
        },
        _ => VALUES,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_kinds_of_one_namespace_collide() {
        use SymbolKind::*;
        for (language, left, right, together) in [
            (Language::Php, Method, Method, true),
            (Language::Php, Method, Property, false),
            (Language::Php, Method, Constant, false),
            (Language::Php, Class, Function, false),
            (Language::TypeScript, Interface, Constant, false),
            (Language::TypeScript, Class, Function, true),
            (Language::Rust, Field, Method, false),
            (Language::Rust, Struct, Trait, true),
            (Language::CSharp, Property, Method, true),
            (Language::Python, Class, Function, true),
        ] {
            let shared = namespaces(language, left) & namespaces(language, right) != 0;
            assert_eq!(shared, together, "{language:?} {left:?} {right:?}");
        }
    }
}
