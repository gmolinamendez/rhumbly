//! Binding forms the hint scan does not model. A name bound by one of them between a
//! declaration and the receiver may no longer have the declared type, so no hint is recorded.

use super::{Scan, same_binding};
use rhumbly_core::Language;
use tree_sitter::Node;

/// Whether `node` introduces `name` through a form other than a plain local declaration.
pub(super) fn rebinds(scan: &Scan<'_, '_>, node: Node<'_>, name: &str) -> bool {
    let kind = node.kind();
    let named = matches!(
        (scan.language, kind),
        (Language::Rust, "identifier" | "shorthand_field_identifier")
            | (Language::CSharp, "identifier")
            | (Language::Php, "variable_name")
    );
    if !named
        || !scan
            .text(node)
            .is_some_and(|candidate| same_binding(scan.language, candidate, name))
    {
        return false;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    match scan.language {
        Language::Rust => rust(parent, node),
        Language::TypeScript | Language::JavaScript | Language::Python | Language::Go => false,
        Language::CSharp => csharp(parent, node),
        Language::Php => php_binds(parent, node),
    }
}

fn rust(parent: Node<'_>, node: Node<'_>) -> bool {
    match parent.kind() {
        "tuple_pattern"
        | "tuple_struct_pattern"
        | "struct_pattern"
        | "field_pattern"
        | "captured_pattern"
        | "slice_pattern"
        | "reference_pattern"
        | "mut_pattern"
        | "or_pattern"
        | "match_pattern"
        | "ref_pattern"
        | "closure_parameters" => true,
        "let_condition" | "for_expression" => parent.child_by_field_name("pattern") == Some(node),
        _ => false,
    }
}

fn csharp(parent: Node<'_>, node: Node<'_>) -> bool {
    match parent.kind() {
        "foreach_statement" => parent.child_by_field_name("left") == Some(node),
        "declaration_expression" | "declaration_pattern" => {
            parent.child_by_field_name("type") != Some(node)
        }
        "catch_declaration" => parent.child_by_field_name("name") == Some(node),
        "tuple_pattern"
        | "recursive_pattern"
        | "single_variable_designation"
        | "parenthesized_variable_designation"
        | "var_pattern"
        | "from_clause"
        | "let_clause"
        | "join_clause"
        | "query_continuation"
        | "implicit_parameter" => true,
        _ => false,
    }
}

/// Whether a PHP variable under `parent` is bound by a form other than a plain assignment.
pub(super) fn php_binds(parent: Node<'_>, node: Node<'_>) -> bool {
    match parent.kind() {
        // The first child is the iterated expression; the rest are the key and value.
        "foreach_statement" => parent.named_child(0) != Some(node),
        "pair" => parent
            .parent()
            .is_some_and(|owner| owner.kind() == "foreach_statement"),
        "list_literal" | "anonymous_function_use_clause" | "global_declaration" => true,
        "array_element_initializer" => parent
            .parent()
            .is_some_and(|owner| owner.kind() == "list_literal"),
        // A reference makes the name an alias: `foreach ($xs as &$a)`, `use (&$a)`, `[&$a]`.
        "by_ref" => true,
        "catch_clause" | "static_variable_declaration" => {
            parent.child_by_field_name("name") == Some(node)
        }
        _ => false,
    }
}
