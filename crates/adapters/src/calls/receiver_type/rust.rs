use super::{Scan, outside, shadow};
use tree_sitter::Node;

/// Owning and shared-pointer wrappers: a method call may reach the wrapper or what it holds.
const WRAPPERS: [&str; 12] = [
    "Box", "Rc", "Arc", "RefCell", "Cell", "Option", "Result", "Vec", "Cow", "Mutex", "RwLock",
    "Pin",
];

pub(super) fn infer<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
) -> Option<&'source str> {
    let hint = match receiver.kind() {
        "identifier" => variable_type(scan, receiver, scan.text(receiver)?),
        "field_expression" if receiver.child_by_field_name("value")?.kind() == "self" => {
            field_type(scan, receiver)
        }
        _ => None,
    }?;
    // A type parameter names no concrete type, and a wrapper hides the type it holds.
    (!WRAPPERS.contains(&hint) && !is_type_parameter(scan, receiver, hint)?).then_some(hint)
}

pub(super) fn macro_variable<'source>(
    scan: &mut Scan<'source, '_>,
    anchor: Node<'_>,
    name: &str,
) -> Option<&'source str> {
    let hint = variable_type(scan, anchor, name)?;
    (!WRAPPERS.contains(&hint) && !is_type_parameter(scan, anchor, hint)?).then_some(hint)
}

fn is_type_parameter(scan: &mut Scan<'_, '_>, receiver: Node<'_>, hint: &str) -> Option<bool> {
    let mut current = receiver.parent();
    while let Some(node) = current {
        scan.visit()?;
        if matches!(node.kind(), "function_item" | "impl_item" | "trait_item")
            && declares_parameter(scan, node, hint)?
        {
            return Some(true);
        }
        current = node.parent();
    }
    Some(false)
}

fn declares_parameter(scan: &mut Scan<'_, '_>, owner: Node<'_>, hint: &str) -> Option<bool> {
    let Some(list) = owner.child_by_field_name("type_parameters") else {
        return Some(false);
    };
    let source = scan.source;
    let found = scan.find_child(list, |parameter| {
        parameter
            .child_by_field_name("name")
            .and_then(|name| crate::names::source_text(source, name))
            == Some(hint)
    })?;
    Some(found.is_some())
}

fn declares(scan: &Scan<'_, '_>, node: Node<'_>, name: &str) -> bool {
    node.kind() == "let_declaration" && scan.named(node, "pattern", name)
}

fn variable_type<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    name: &str,
) -> Option<&'source str> {
    let member = scan.ancestor(receiver, |node| {
        matches!(node.kind(), "function_item" | "closure_expression")
    })?;
    let body = member.child_by_field_name("body")?;
    let latest = scan.earlier(
        body,
        receiver.start_byte(),
        |node, position| match node.kind() {
            "function_item" | "closure_expression" => true,
            "block" | "match_arm" | "for_expression" | "while_expression" | "if_expression" => {
                outside(node, position)
            }
            _ => false,
        },
        |scan, node| declares(scan, node, name) || shadow::rebinds(scan, node, name),
    )?;
    let local = match latest {
        Some(node) if declares(scan, node, name) => Some(node),
        // A pattern the scan does not model rebinds the name.
        Some(_) => return None,
        None => None,
    };
    if let Some(local) = local {
        return match local.child_by_field_name("type") {
            Some(declared) => scan.type_name(declared),
            None => initializer_type(scan, local.child_by_field_name("value")?),
        };
    }
    let parameter = scan.parameter(member, "pattern", name)??;
    scan.type_name(parameter.child_by_field_name("type")?)
}

fn initializer_type<'source>(scan: &mut Scan<'source, '_>, node: Node<'_>) -> Option<&'source str> {
    let mut path = match node.kind() {
        "struct_expression" => node.child_by_field_name("name")?,
        "call_expression" => {
            let mut function = node.child_by_field_name("function")?;
            if function.kind() == "generic_function" {
                function = function.child_by_field_name("function")?;
            }
            function.child_by_field_name("path")?
        }
        _ => return None,
    };
    loop {
        scan.visit()?;
        match path.kind() {
            "scoped_type_identifier" | "scoped_identifier" => {
                path = path.child_by_field_name("path")?;
            }
            "generic_type" | "generic_type_with_turbofish" => {
                path = path.child_by_field_name("type")?;
            }
            "identifier" | "type_identifier" => {
                let name = scan.type_name(path)?;
                return name
                    .chars()
                    .next()
                    .is_some_and(char::is_uppercase)
                    .then_some(name);
            }
            _ => return None,
        }
    }
}

fn field_type<'source>(scan: &mut Scan<'source, '_>, receiver: Node<'_>) -> Option<&'source str> {
    let field = receiver.child_by_field_name("field")?;
    if field.kind() != "field_identifier" {
        return None;
    }
    let name = scan.text(field)?;
    let implementation = scan.ancestor(receiver, |node| node.kind() == "impl_item")?;
    let mut target = implementation.child_by_field_name("type")?;
    if target.kind() == "generic_type" {
        target = target.child_by_field_name("type")?;
    }
    let scope = implementation.parent()?;
    let declaration = struct_declaration(scan, scope, target)?;
    let body = declaration.child_by_field_name("body")?;
    let source = scan.source;
    let field = scan.find_child(body, |node| {
        node.kind() == "field_declaration"
            && node
                .child_by_field_name("name")
                .and_then(|name| crate::names::source_text(source, name))
                == Some(name)
    })??;
    let hint = scan.type_name(field.child_by_field_name("type")?)?;
    // A parameter of the struct is not the concrete type the impl names.
    (!declares_parameter(scan, declaration, hint)?).then_some(hint)
}

fn struct_declaration<'tree>(
    scan: &mut Scan<'_, '_>,
    mut scope: Node<'tree>,
    target: Node<'tree>,
) -> Option<Node<'tree>> {
    let mut segments = Vec::new();
    let mut path = target;
    while path.kind() == "scoped_type_identifier" || path.kind() == "scoped_identifier" {
        scan.visit()?;
        segments.push(scan.text(path.child_by_field_name("name")?)?);
        path = path.child_by_field_name("path")?;
    }
    match path.kind() {
        "self" => {}
        "super" => scope = scope.parent()?.parent()?,
        "crate" => {
            // The syntax tree cannot tell whether this file is the crate root.
            if scope.kind() != "source_file" {
                return None;
            }
        }
        "identifier" | "type_identifier" => segments.push(scan.text(path)?),
        _ => return None,
    }
    let structure = segments.first().copied()?;
    let source = scan.source;
    for module in segments.iter().skip(1).rev() {
        scope = scan
            .find_child(scope, |node| {
                node.kind() == "mod_item"
                    && node
                        .child_by_field_name("name")
                        .and_then(|name| crate::names::source_text(source, name))
                        == Some(*module)
            })??
            .child_by_field_name("body")?;
    }
    scan.find_child(scope, |node| {
        node.kind() == "struct_item"
            && node
                .child_by_field_name("name")
                .and_then(|name| crate::names::source_text(source, name))
                == Some(structure)
    })?
}
