use crate::names;
use rhumbly_core::SymbolKind;
use tree_sitter::Node;

pub(crate) fn declaration(node: Node<'_>) -> Option<SymbolKind> {
    use SymbolKind::*;
    Some(match node.kind() {
        "function_declaration" => Function,
        "method_declaration" => Method,
        "method_elem" if named_interface_method(node) => Method,
        "type_spec" if top_level(node, "type_declaration") => {
            match node.child_by_field_name("type")?.kind() {
                "struct_type" => Struct,
                "interface_type" => Interface,
                _ => TypeAlias,
            }
        }
        "type_alias" if top_level(node, "type_declaration") => TypeAlias,
        "const_spec" if top_level(node, "const_declaration") => Constant,
        "var_spec" if top_level(node, "var_declaration") => Static,
        _ => return None,
    })
}

fn named_interface_method(node: Node<'_>) -> bool {
    node.parent()
        .and_then(|interface| interface.parent())
        .is_some_and(|owner| owner.kind() == "type_spec" && top_level(owner, "type_declaration"))
}

fn top_level(node: Node<'_>, kind: &str) -> bool {
    let Some(mut declaration) = node.parent() else {
        return false;
    };
    if declaration.kind() == "var_spec_list" {
        let Some(parent) = declaration.parent() else {
            return false;
        };
        declaration = parent;
    }
    declaration.kind() == kind
        && declaration
            .parent()
            .is_some_and(|parent| parent.kind() == "source_file")
}

pub(crate) fn receiver_name<'source>(
    source: &'source [u8],
    method: Node<'_>,
) -> Option<&'source str> {
    let receiver = method.child_by_field_name("receiver")?;
    let parameter = names::child(receiver, "parameter_declaration")?;
    local_type_name(source, parameter.child_by_field_name("type")?)
}

pub(crate) fn type_name<'source>(source: &'source [u8], node: Node<'_>) -> Option<&'source str> {
    let node = named_type(node)?;
    let name = match node.kind() {
        "qualified_type" => node.child_by_field_name("name")?,
        _ => node,
    };
    identifier(source, name)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GoTypeName<'source> {
    Local(&'source str),
    Qualified {
        package: &'source str,
        name: &'source str,
        pos: usize,
    },
}

pub(crate) fn go_type_name<'source>(
    source: &'source [u8],
    node: Node<'_>,
) -> Option<GoTypeName<'source>> {
    let node = named_type(node)?;
    match node.kind() {
        "type_identifier" => Some(GoTypeName::Local(identifier(source, node)?)),
        "qualified_type" => {
            let package = names::source_text(source, node.child_by_field_name("package")?)?;
            let name = identifier(source, node.child_by_field_name("name")?)?;
            Some(GoTypeName::Qualified {
                package,
                name,
                pos: node.start_byte(),
            })
        }
        _ => None,
    }
}

pub(crate) fn local_type_name<'source>(
    source: &'source [u8],
    node: Node<'_>,
) -> Option<&'source str> {
    identifier(source, named_type(node)?)
}

fn identifier<'source>(source: &'source [u8], node: Node<'_>) -> Option<&'source str> {
    if node.kind() != "type_identifier" {
        return None;
    }
    let name = names::source_text(source, node)?;
    (name.chars().count() <= names::MAX_NAME_CHARS).then_some(name)
}

fn named_type(mut node: Node<'_>) -> Option<Node<'_>> {
    if node.has_error() {
        return None;
    }
    for _ in 0..32 {
        node = match node.kind() {
            "pointer_type" => node
                .named_children(&mut node.walk())
                .find(|child| !child.is_extra())?,
            "generic_type" => node.child_by_field_name("type")?,
            "type_identifier" | "qualified_type" => return Some(node),
            _ => return None,
        };
    }
    None
}

pub(super) fn bases(node: Node<'_>, mut visit: impl FnMut(Node<'_>)) {
    let Some(ty) = node.child_by_field_name("type") else {
        return;
    };
    match ty.kind() {
        "struct_type" => {
            if let Some(fields) = names::child(ty, "field_declaration_list") {
                for field in fields.named_children(&mut fields.walk()) {
                    if field.kind() == "field_declaration"
                        && field.child_by_field_name("name").is_none()
                        && let Some(base) = field.child_by_field_name("type")
                    {
                        visit(base);
                    }
                }
            }
        }
        "interface_type" => {
            for element in ty
                .named_children(&mut ty.walk())
                .filter(|node| node.kind() == "type_elem")
            {
                let mut cursor = element.walk();
                let mut terms = element
                    .named_children(&mut cursor)
                    .filter(|node| !node.is_extra());
                if let Some(base) = terms.next()
                    && terms.next().is_none()
                    && matches!(
                        base.kind(),
                        "type_identifier" | "qualified_type" | "generic_type"
                    )
                {
                    visit(base);
                }
            }
        }
        _ => {}
    }
}
