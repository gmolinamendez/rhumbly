use super::Walker;
use crate::{arity::extension_parameter, calls::receiver_type, names};
use rhumbly_core::{
    ANY_EXTENSION_RECEIVER as ANY_RECEIVER, ExtractedSymbol, Language, MAX_BASES_PER_TYPE,
    MAX_SYMBOL_BASES, SymbolKind, split_arity,
};
use tree_sitter::Node;

impl Walker<'_> {
    pub(super) fn hierarchy(&mut self, node: Node<'_>, symbol: &mut ExtractedSymbol) {
        if self.language == Language::CSharp && symbol.kind == SymbolKind::Method {
            symbol.extension_receiver = extension_receiver(self.source, node);
        }
        // A C# enum's `: byte` names its underlying type, not a base type.
        let writes_bases = match self.language {
            Language::Rust => matches!(symbol.kind, SymbolKind::Impl | SymbolKind::Trait),
            Language::CSharp => symbol.kind != SymbolKind::Enum,
            Language::Php
            | Language::TypeScript
            | Language::JavaScript
            | Language::Python
            | Language::Go => true,
        };
        if !writes_bases
            || !(SymbolKind::BASE_TYPES.contains(&symbol.kind) || symbol.kind == SymbolKind::Impl)
        {
            return;
        }
        let mut bases = Vec::new();
        let mut total = 0u32;
        let mut invalid = false;
        visit_bases(self.language, node, |base| {
            total = total.saturating_add(1);
            if total as usize > MAX_BASES_PER_TYPE || invalid {
                return;
            }
            match receiver_type::type_name(self.language, self.source, base) {
                Some(name)
                    if !bases.iter().any(|existing: &String| {
                        existing == &name
                            || self.language == Language::Php
                                && existing.eq_ignore_ascii_case(&name)
                    }) =>
                {
                    bases.push(name)
                }
                Some(_) => {}
                None => invalid = true,
            }
        });
        if total as usize > MAX_BASES_PER_TYPE || invalid {
            self.skip_bases(total);
            return;
        }
        let retained = bases.len().min(MAX_SYMBOL_BASES - self.base_count);
        self.skip_bases(u32::try_from(bases.len() - retained).unwrap_or(u32::MAX));
        bases.truncate(retained);
        self.base_count += retained;
        symbol.bases = bases;
    }

    fn skip_bases(&mut self, count: u32) {
        if count != 0 {
            self.extraction.status = rhumbly_core::ExtractionStatus::Partial;
            self.extraction.skipped_symbols = self.extraction.skipped_symbols.saturating_add(count);
        }
    }
}

fn visit_bases(language: Language, node: Node<'_>, mut visit: impl FnMut(Node<'_>)) {
    if language == Language::Go {
        return super::go::bases(node, visit);
    }
    if matches!(
        language,
        Language::TypeScript | Language::JavaScript | Language::Python
    ) {
        return super::script::bases(language, node, visit);
    }
    if language == Language::Rust {
        if let Some(trait_name) = node.child_by_field_name("trait") {
            visit(trait_name);
        } else if let Some(bounds) = node.child_by_field_name("bounds") {
            let mut cursor = bounds.walk();
            for child in bounds.named_children(&mut cursor) {
                if !child.is_extra()
                    && !matches!(
                        child.kind(),
                        "lifetime"
                            | "removed_trait_bound"
                            | "use_bound"
                            | "higher_ranked_trait_bound"
                            | "function_type"
                    )
                {
                    visit(child);
                }
            }
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match (language, child.kind()) {
            (Language::CSharp, "base_list") => {
                base_entries(child, "argument_list", &mut visit);
            }
            (Language::Php, "base_clause" | "class_interface_clause") => {
                base_entries(child, "", &mut visit);
            }
            (Language::Php, "declaration_list" | "enum_declaration_list") => {
                let mut body = child.walk();
                for statement in child.named_children(&mut body) {
                    if statement.kind() == "use_declaration" {
                        base_entries(statement, "use_list", &mut visit);
                    }
                }
            }
            _ => {}
        }
    }
}

fn base_entries(list: Node<'_>, skip_kind: &str, visit: &mut impl FnMut(Node<'_>)) {
    let mut cursor = list.walk();
    for child in list.named_children(&mut cursor) {
        if !child.is_extra() && child.kind() != skip_kind {
            let base = if child.kind() == "primary_constructor_base_type" {
                child.child_by_field_name("type").unwrap_or(child)
            } else {
                child
            };
            visit(base);
        }
    }
}

fn extension_receiver(source: &[u8], method: Node<'_>) -> Option<String> {
    let declared = extension_parameter(source, method)?.child_by_field_name("type")?;
    let name = receiver_type::type_name(Language::CSharp, source, declared);
    if accepts_any_receiver(source, method, declared, name.as_deref()) {
        return Some(ANY_RECEIVER.to_owned());
    }
    name
}

/// An extension on `object` or on one of the method's own type parameters applies to every
/// receiver, so it is recorded as the literal `*` rather than as a type name.
fn accepts_any_receiver(
    source: &[u8],
    method: Node<'_>,
    declared: Node<'_>,
    name: Option<&str>,
) -> bool {
    if declared.kind() == "predefined_type" {
        return names::source_text(source, declared) == Some("object");
    }
    let (Some((name, _)), Some(parameters)) = (
        name.map(split_arity),
        method.child_by_field_name("type_parameters"),
    ) else {
        return false;
    };
    let mut cursor = parameters.walk();
    parameters.named_children(&mut cursor).any(|parameter| {
        parameter
            .child_by_field_name("name")
            .and_then(|parameter| names::source_text(source, parameter))
            == Some(name)
    })
}
