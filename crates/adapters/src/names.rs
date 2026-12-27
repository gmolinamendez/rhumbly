use rhumbly_core::ByteRange;
use std::str;
use tree_sitter::Node;

pub(super) const MAX_NAME_CHARS: usize = 1024;
pub(super) const MAX_CONTAINER_CHARS: usize = 4096;

pub(super) fn declarations<'tree>(
    node: Node<'tree>,
    mut emit: impl FnMut(Option<Node<'tree>>) -> bool,
) {
    match node.kind() {
        "field_declaration" | "event_field_declaration" => {
            match child(node, "variable_declaration") {
                Some(declaration) => {
                    emit_elements(declaration, "variable_declarator", field_name, emit);
                }
                // A Rust struct or union field names itself.
                None => {
                    emit(field_name(node));
                }
            }
        }
        "indexer_declaration" => {
            let mut cursor = node.walk();
            emit(
                node.children(&mut cursor)
                    .find(|child| child.kind() == "this"),
            );
        }
        // The C# grammar flattens positional `params` into the record's parameter list.
        "identifier" => {
            emit(Some(node));
        }
        "property_promotion_parameter" => {
            emit(php_parameter_name(node).and_then(|variable| child(variable, "name")));
        }
        "property_declaration" if field_name(node).is_none() => {
            emit_elements(
                node,
                "property_element",
                |node| field_name(node).and_then(|variable| child(variable, "name")),
                emit,
            );
        }
        "const_declaration" => {
            emit_elements(node, "const_element", |node| child(node, "name"), emit);
        }
        "const_spec" | "var_spec" => {
            for name in node
                .children_by_field_name("name", &mut node.walk())
                .filter(|name| name.kind() == "identifier")
            {
                if !emit(Some(name)) {
                    break;
                }
            }
        }
        "field_definition" => {
            emit(node.child_by_field_name("property"));
        }
        "impl_item" => {
            emit(node.child_by_field_name("type").and_then(rust_impl));
        }
        _ => {
            emit(field_name(node));
        }
    }
}

fn field_name(node: Node<'_>) -> Option<Node<'_>> {
    node.child_by_field_name("name")
}

pub(super) fn php_parameter_name(node: Node<'_>) -> Option<Node<'_>> {
    let name = field_name(node)?;
    if name.kind() == "by_ref" {
        child(name, "variable_name")
    } else {
        Some(name)
    }
}

pub(super) fn child<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|node| node.kind() == kind)
}

pub(super) fn range(node: Node<'_>) -> Option<ByteRange> {
    let start = u64::try_from(node.start_byte()).ok()?;
    let end = u64::try_from(node.end_byte()).ok()?;
    let range = ByteRange::new(start, end).ok()?;
    (!range.is_empty()).then_some(range)
}

pub(super) fn definition_range(node: Node<'_>) -> Option<ByteRange> {
    let node_range = range(node)?;
    if node.kind() == "identifier" {
        // A flattened C# positional `params` property arrives as its name node.
        let declared = node.parent()?.child_by_field_name("type")?;
        return ByteRange::new(range(declared)?.start(), node_range.end()).ok();
    }
    Some(node_range)
}

fn emit_elements<'tree>(
    node: Node<'tree>,
    kind: &str,
    name: impl Fn(Node<'tree>) -> Option<Node<'tree>>,
    mut emit: impl FnMut(Option<Node<'tree>>) -> bool,
) {
    let mut cursor = node.walk();
    for element in node
        .named_children(&mut cursor)
        .filter(|child| child.kind() == kind)
    {
        if !emit(name(element)) {
            return;
        }
    }
}

fn rust_impl(mut node: Node<'_>) -> Option<Node<'_>> {
    loop {
        match node.kind() {
            "generic_type" | "reference_type" | "pointer_type" => {
                node = node.child_by_field_name("type")?;
            }
            "scoped_identifier" | "scoped_type_identifier" => return field_name(node),
            _ => return Some(node),
        }
    }
}

pub(super) fn source_text<'source>(source: &'source [u8], node: Node<'_>) -> Option<&'source str> {
    let text = str::from_utf8(source.get(node.byte_range())?).ok()?;
    (!text.is_empty() && !text.contains('\0') && !node.has_error()).then_some(text)
}

pub(super) fn namespace<'tree>(
    source: &[u8],
    root: Node<'tree>,
    container: &mut Option<String>,
) -> Option<Node<'tree>> {
    if root.has_error() {
        return None;
    }
    if root.kind() == "namespace_name" {
        let mut cursor = root.walk();
        let mut segments = root
            .named_children(&mut cursor)
            .filter(|node| !node.is_extra())
            .peekable();
        while let Some(segment) = segments.next() {
            if segment.kind() != "name" {
                return None;
            }
            if segments.peek().is_none() {
                return Some(segment);
            }
            append_segment(container, source_text(source, segment)?)?;
        }
        return None;
    }
    let (name, qualifiers) = csharp_namespace(source, root)?;
    for segment in qualifiers.into_iter().rev() {
        append_segment(container, segment)?;
    }
    Some(name)
}

fn csharp_namespace<'source, 'tree>(
    source: &'source [u8],
    root: Node<'tree>,
) -> Option<(Node<'tree>, Vec<&'source str>)> {
    let mut node = root;
    let mut identifiers = Vec::new();
    let mut chars = 0;
    let name = if node.kind() == "qualified_name" {
        field_name(node)?
    } else {
        node
    };
    while node.kind() == "qualified_name" {
        let qualifier = node.child_by_field_name("qualifier")?;
        let segment = if qualifier.kind() == "qualified_name" {
            field_name(qualifier)?
        } else {
            qualifier
        };
        if segment.kind() != "identifier" {
            return None;
        }
        let text = source_text(source, segment)?;
        chars += text.chars().count() + usize::from(!identifiers.is_empty());
        if chars > MAX_CONTAINER_CHARS {
            return None;
        }
        identifiers.push(text);
        node = qualifier;
    }
    (name.kind() == "identifier").then_some((name, identifiers))
}

pub(super) fn append_segment(container: &mut Option<String>, name: &str) -> Option<()> {
    let prefix_chars = container
        .as_ref()
        .map_or(0, |prefix| prefix.chars().count() + 1);
    if prefix_chars + name.chars().count() > MAX_CONTAINER_CHARS {
        return None;
    }
    match container {
        Some(prefix) => {
            prefix.push('.');
            prefix.push_str(name);
        }
        None => *container = Some(name.to_owned()),
    }
    Some(())
}
