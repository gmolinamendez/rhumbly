use super::{Budget, RECEIVER_NODES, Scan};
use crate::names;
use rhumbly_core::{Language, MAX_TYPE_ARITY, split_global, with_arity};
use std::time::{Duration, Instant};
use tree_sitter::Node;

/// A written type name and its generic arity, when the language records one.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct TypeRef<'source> {
    pub(super) name: &'source str,
    pub(super) arity: Option<u8>,
}

/// The type name as a stored hint: C# names keep their arity as a `` `N `` suffix. Base and
/// extension-receiver names stay short-name hints, so a PHP global-namespace marker is dropped.
pub(crate) fn type_name(language: Language, source: &[u8], node: Node<'_>) -> Option<String> {
    if language == Language::Go {
        return crate::walk::go::type_name(source, node).map(str::to_owned);
    }
    let mut budget = Budget::new(RECEIVER_NODES, Instant::now(), Duration::MAX);
    let ty = Scan::new(source, language, &mut budget).type_ref(node)?;
    Some(with_arity(split_global(ty.name).0, ty.arity))
}

impl<'source> Scan<'source, '_> {
    pub(super) fn type_name(&mut self, node: Node<'_>) -> Option<&'source str> {
        self.type_ref(node).map(|ty| ty.name)
    }

    pub(super) fn type_ref(&mut self, mut node: Node<'_>) -> Option<TypeRef<'source>> {
        // The arity of the last generic segment: None until a generic name is crossed.
        let mut generic = None;
        loop {
            self.visit()?;
            if node.is_error() || node.is_missing() {
                return None;
            }
            node = match node.kind() {
                "generic_type" if self.language == Language::TypeScript => {
                    node.child_by_field_name("name")?
                }
                "generic_type" if self.language == Language::Python => {
                    self.find_child(node, |_| true)??
                }
                "type" | "type_annotation" | "instantiation_expression" => {
                    self.find_child(node, |_| true)??
                }
                "nested_type_identifier" => node.child_by_field_name("name")?,
                "attribute" => node.child_by_field_name("attribute")?,
                "subscript" if self.language == Language::Python => {
                    node.child_by_field_name("value")?
                }
                "member_expression" => node.child_by_field_name("property")?,
                "member_type" => {
                    node.named_child(u32::try_from(node.named_child_count().checked_sub(1)?).ok()?)?
                }
                "reference_type"
                | "generic_type"
                | "generic_type_with_turbofish"
                | "nullable_type" => node.child_by_field_name("type")?,
                "dynamic_type" | "abstract_type" => node.child_by_field_name("trait")?,
                "scoped_type_identifier" | "scoped_identifier" | "alias_qualified_name" => {
                    node.child_by_field_name("name")?
                }
                "qualified_name" | "relative_name" => {
                    if let Some(name) = self.global_name(node) {
                        return Some(TypeRef { name, arity: None });
                    }
                    match node.child_by_field_name("name") {
                        Some(name) => name,
                        None => self.find_child(node, |child| child.kind() == "name")??,
                    }
                }
                "generic_name" => {
                    generic = Some(self.type_argument_count(node)?);
                    self.find_child(node, |child| child.kind() == "identifier")??
                }
                "optional_type" | "named_type" => self.find_child(node, |_| true)??,
                "identifier"
                | "type_identifier"
                | "name"
                | "predefined_type"
                | "primitive_type"
                | "property_identifier" => {
                    let name = self.valid_type_name(node)?;
                    let written = self.language == Language::CSharp && node.kind() == "identifier";
                    return Some(TypeRef {
                        name,
                        arity: if written {
                            generic.unwrap_or(Some(0))
                        } else {
                            None
                        },
                    });
                }
                _ => return None,
            };
        }
    }

    /// Number of type arguments a generic name is written with. None when the list is damaged,
    /// empty (`typeof(Foo<>)`) or longer than the arity grammar allows.
    fn type_argument_count(&mut self, generic: Node<'_>) -> Option<Option<u8>> {
        let Some(list) = self.find_child(generic, |child| child.kind() == "type_argument_list")?
        else {
            return Some(None);
        };
        let mut count = 0usize;
        let mut damaged = list.has_error();
        let mut cursor = list.walk();
        for child in list
            .named_children(&mut cursor)
            .filter(|child| !child.is_extra())
        {
            self.visit()?;
            damaged |= child.is_error() || child.is_missing();
            count += 1;
        }
        Some(
            u8::try_from(count)
                .ok()
                .filter(|&count| !damaged && (1..=MAX_TYPE_ARITY).contains(&count)),
        )
    }

    /// A PHP name written `\Name` lives in the global namespace. The result keeps the leading
    /// `\` as the hint's global-namespace marker. Longer qualified names stay short-name hints.
    fn global_name(&self, node: Node<'_>) -> Option<&'source str> {
        if self.language != Language::Php || node.kind() != "qualified_name" {
            return None;
        }
        let text = self.text(node)?;
        let (name, global) = split_global(text);
        (global
            && name
                .chars()
                .all(|character| character == '_' || character.is_alphanumeric())
            && self.valid_type_name(node).is_some())
        .then_some(text)
    }

    fn valid_type_name(&self, node: Node<'_>) -> Option<&'source str> {
        let name = self.text(node)?;
        (!["dynamic", "var", "mixed", "object", "self", "static"]
            .iter()
            .any(|reserved| {
                name == *reserved
                    || self.language == Language::Php && name.eq_ignore_ascii_case(reserved)
            })
            && !(self.language == Language::Rust && name == "Self")
            && name.chars().count() <= names::MAX_NAME_CHARS
            && !name.chars().any(char::is_control))
        .then_some(name)
    }
}
