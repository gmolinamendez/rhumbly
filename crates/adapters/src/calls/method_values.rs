//! C# methods passed as arguments, such as the handler in `app.MapGet("/", Api.Get)`.

use super::{csharp_name, receiver_type::ReceiverTypes};
use crate::names;
use rhumbly_core::{ExtractedReference, ReceiverKind, ReferenceKind};
use std::collections::HashSet;
use tree_sitter::Node;

/// Names of the methods and local functions declared in one file, collected on first use.
#[derive(Default)]
pub(crate) struct DeclaredMethods(Option<HashSet<String>>);

impl DeclaredMethods {
    fn contains(&mut self, source: &[u8], node: Node<'_>, name: &str) -> bool {
        self.0
            .get_or_insert_with(|| collect(source, root(node)))
            .contains(name)
    }
}

fn root(mut node: Node<'_>) -> Node<'_> {
    while let Some(parent) = node.parent() {
        node = parent;
    }
    node
}

fn collect(source: &[u8], root: Node<'_>) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if matches!(
            node.kind(),
            "method_declaration" | "local_function_statement"
        ) && let Some(name) = node
            .child_by_field_name("name")
            .and_then(|name| names::source_text(source, name))
        {
            found.insert(name.to_owned());
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return found;
            }
        }
    }
}

/// The name and receiver of an argument that may be a method.
pub(crate) fn site<'tree>(
    argument: Node<'tree>,
    source: &[u8],
) -> Option<(Node<'tree>, Node<'tree>, Option<Node<'tree>>)> {
    if argument.kind() != "argument" || argument.has_error() {
        return None;
    }
    let call = argument
        .parent()
        .filter(|list| list.kind() == "argument_list")?
        .parent()?;
    // `nameof(Api.Get)` yields text, not the method.
    if call
        .child_by_field_name("function")
        .is_some_and(|function| names::source_text(source, function) == Some("nameof"))
    {
        return None;
    }
    let value = argument.named_child(
        u32::try_from(argument.named_child_count())
            .ok()?
            .checked_sub(1)?,
    )?;
    if !matches!(
        value.kind(),
        "identifier" | "generic_name" | "member_access_expression"
    ) {
        return None;
    }
    let (name, receiver) = csharp_name(value)?;
    (name.kind() == "identifier").then_some((value, name, receiver))
}

/// The reference for a possible method value. None without evidence of which type it is on: a
/// bare name must be declared as a method in this file, and a receiver must have a known type.
pub(crate) fn reference(
    source: &[u8],
    (value, name, receiver): (Node<'_>, Node<'_>, Option<Node<'_>>),
    enclosing: Option<u32>,
    receiver_types: &mut ReceiverTypes,
    declared: &mut DeclaredMethods,
) -> Option<ExtractedReference> {
    if receiver.is_none()
        && !(declared.contains(source, value, names::source_text(source, name)?)
            && receiver_types.unbound_in_members(source, name))
    {
        return None;
    }
    let mut reference = super::reference(
        source,
        value,
        (name, receiver),
        enclosing,
        receiver_types,
        ReferenceKind::MethodValue,
        true,
    )?;
    reference.argument_count = None;
    (reference.receiver != ReceiverKind::Expression
        || reference.receiver_type.is_some()
        || reference.receiver_path.is_some())
    .then_some(reference)
}
