//! Transient declaration shapes for working-tree comparison.

use crate::{AdapterError, ExtractLimits, names, parse, walk};
use rhumbly_core::{ByteRange, Extraction, Language};
use rhumbly_workspace::git::lf_line_endings;
use std::{borrow::Cow, collections::BTreeMap, ops::Range, sync::Arc, time::Instant};
use tree_sitter::Node;

/// Syntactic visibility and signature, independent of implementation text.
#[derive(Debug)]
pub struct ContractShape {
    pub surface: bool,
    pub visibility: Vec<String>,
    pub signature: Vec<u8>,
    pub body: Option<Range<usize>>,
    pub required_member: bool,
}

pub type ContractShapes = BTreeMap<(u64, u64), Arc<ContractShape>>;

/// Extracts comparison-only metadata using the same bounded parse as declaration extraction.
/// With `crlf_checkout`, signature tokens that span lines read CRLF as LF.
pub fn extract_contracts(
    language: Language,
    source: &[u8],
    limits: &ExtractLimits,
    crlf_checkout: bool,
) -> Result<(Extraction, ContractShapes), AdapterError> {
    if source.len() > limits.max_input_bytes || u32::try_from(source.len()).is_err() {
        return Err(AdapterError::InputTooLarge);
    }
    let started = Instant::now();
    let tree = parse(language, source, started, limits.timeout)?;
    let extraction = walk::extract(language, &tree, source, limits, started)?;
    let mut shapes = BTreeMap::new();
    let mut signature_bytes = 0;
    for symbol in &extraction.symbols {
        if started.elapsed() >= limits.timeout {
            return Err(AdapterError::Timeout);
        }
        if let std::collections::btree_map::Entry::Vacant(slot) =
            shapes.entry((symbol.range.start(), symbol.range.end()))
            && let Some(node) = declaration_node(tree.root_node(), symbol.range)
            && !node.has_error()
        {
            let depth = limits.max_depth.min(256);
            let declaration = shape(language, node, source, depth, crlf_checkout)?;
            signature_bytes += declaration.signature.len();
            if signature_bytes > 32 * 1024 * 1024 {
                break;
            }
            slot.insert(Arc::new(declaration));
        }
    }
    Ok((extraction, shapes))
}

fn declaration_node(root: Node<'_>, range: ByteRange) -> Option<Node<'_>> {
    let mut node = root.descendant_for_byte_range(range.start() as usize, range.end() as usize)?;
    if names::definition_range(node) != Some(range) && node.kind() == "parameter_list" {
        node = node.child_by_field_name("name")?;
    }
    (names::definition_range(node) == Some(range)).then_some(node)
}

fn shape(
    language: Language,
    node: Node<'_>,
    source: &[u8],
    max_depth: usize,
    crlf_checkout: bool,
) -> Result<ContractShape, AdapterError> {
    let visibility = visibility(language, node, source);
    let mut signature = Vec::new();
    let mut cursor = node.walk();
    let mut body = None;
    for child in node.children(&mut cursor) {
        if is_visibility(child, source) {
            continue;
        }
        if implementation(node, child) {
            if child.kind() == "field_declaration_list" {
                signature.extend_from_slice(b"{}");
            } else {
                body = Some(child.byte_range());
            }
            continue;
        }
        // A declaration-only semicolon and a callable body differ in implementation.
        if child.kind() == "accessor_list" {
            body = Some(child.byte_range());
        }
        if child.kind() != ";" {
            append_tokens(child, source, &mut signature, max_depth, crlf_checkout)?;
        }
    }
    if node.child_count() == 0 {
        append_tokens(node, source, &mut signature, max_depth, crlf_checkout)?;
    }
    Ok(ContractShape {
        surface: is_surface(language, node, &visibility),
        visibility,
        signature,
        required_member: body.is_none()
            && (owner_is(node, "trait_item") || owner_is(node, "interface_declaration")),
        body,
    })
}

fn is_visibility(node: Node<'_>, source: &[u8]) -> bool {
    node.kind() == "visibility_modifier"
        || node.kind() == "modifier"
            && matches!(
                source.get(node.byte_range()),
                Some(b"public" | b"protected" | b"internal" | b"private" | b"file")
            )
}

fn visibility(language: Language, node: Node<'_>, source: &[u8]) -> Vec<String> {
    let mut cursor = node.walk();
    let mut modifiers: Vec<_> = node
        .children(&mut cursor)
        .filter(|&child| is_visibility(child, source))
        .filter_map(|child| names::source_text(source, child))
        .map(|value| value.split_whitespace().collect::<String>())
        .collect();
    if modifiers.is_empty() {
        let implicit = match language {
            Language::CSharp if owner_is(node, "interface_declaration") => Some("public"),
            Language::CSharp if csharp_type(node) && top_level_type(node) => Some("internal"),
            Language::CSharp => Some("private"),
            Language::Php if php_member(node) => Some("public"),
            _ => None,
        };
        modifiers.extend(implicit.map(str::to_owned));
    }
    modifiers.sort_unstable();
    modifiers
}

fn is_surface(language: Language, node: Node<'_>, visibility: &[String]) -> bool {
    match language {
        Language::Rust => {
            !visibility.is_empty()
                || node.kind() == "trait_item"
                || owner_is(node, "trait_item")
                || rust_trait_impl_member(node)
                || node.kind() == "field_declaration"
                    && node
                        .parent()
                        .and_then(|list| list.parent())
                        .is_some_and(|owner| names::child(owner, "visibility_modifier").is_some())
        }
        Language::CSharp => {
            node.kind() == "interface_declaration"
                || owner_is(node, "interface_declaration")
                || visibility
                    .iter()
                    .any(|value| matches!(value.as_str(), "public" | "protected" | "internal"))
                || node.kind() == "parameter" && owner_is(node, "record_declaration")
        }
        Language::TypeScript | Language::JavaScript | Language::Python | Language::Go => false,
        Language::Php => {
            matches!(
                node.kind(),
                "function_definition"
                    | "class_declaration"
                    | "interface_declaration"
                    | "trait_declaration"
                    | "enum_declaration"
            ) || php_member(node)
                && visibility
                    .iter()
                    .any(|value| matches!(value.as_str(), "public" | "protected"))
        }
    }
}

fn php_member(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "method_declaration"
            | "property_declaration"
            | "property_promotion_parameter"
            | "const_declaration"
    )
}

fn csharp_type(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "class_declaration"
            | "struct_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "delegate_declaration"
    )
}

fn top_level_type(node: Node<'_>) -> bool {
    node.parent().is_some_and(|parent| {
        matches!(
            parent.kind(),
            "compilation_unit" | "file_scoped_namespace_declaration"
        ) || owner_is(node, "namespace_declaration")
    })
}

fn owner_is(node: Node<'_>, kind: &str) -> bool {
    node.parent()
        .and_then(|list| list.parent())
        .is_some_and(|owner| owner.kind() == kind)
}

fn rust_trait_impl_member(node: Node<'_>) -> bool {
    node.parent()
        .and_then(|list| list.parent())
        .is_some_and(|owner| {
            owner.kind() == "impl_item" && owner.child_by_field_name("trait").is_some()
        })
}

fn implementation(parent: Node<'_>, child: Node<'_>) -> bool {
    if matches!(parent.kind(), "enum_item" | "struct_item" | "union_item") {
        // Keep tuple fields and enum variants, which have no individual symbol rows.
        return child.kind() == "field_declaration_list";
    }
    (parent.child_by_field_name("body") == Some(child)
        && child.kind() != "accessor_list"
        && child.kind() != "enum_member_declaration_list")
        || child.kind() == "arrow_expression_clause"
}

fn append_tokens(
    node: Node<'_>,
    source: &[u8],
    output: &mut Vec<u8>,
    depth: usize,
    crlf_checkout: bool,
) -> Result<(), AdapterError> {
    let depth = depth.checked_sub(1).ok_or(AdapterError::ParseFailed)?;
    if node.is_extra() || matches!(node.kind(), "comment" | "line_comment" | "block_comment") {
        return Ok(());
    }
    if node.kind() == "accessor_list" || node.kind() == "accessor_declaration" {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if !implementation(node, child) && child.kind() != ";" {
                append_tokens(child, source, output, depth, crlf_checkout)?;
            }
        }
    } else if node.child_count() == 0 || node.kind().contains("string") {
        if let Some(bytes) = source.get(node.byte_range()) {
            let bytes = if crlf_checkout {
                lf_line_endings(bytes)
            } else {
                Cow::Borrowed(bytes)
            };
            output.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            output.extend_from_slice(&bytes);
        }
    } else {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            append_tokens(child, source, output, depth, crlf_checkout)?;
        }
    }
    Ok(())
}
