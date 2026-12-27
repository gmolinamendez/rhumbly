use super::{
    Head, Scan, aliases::FileBindings, locals, outside, same_binding, shadow, type_name::TypeRef,
};

pub(super) mod awaited;
mod fields;
pub(super) mod services;

use crate::names;
pub(super) use fields::type_owner;
use fields::{static_head, this_member, type_member};
use rhumbly_core::Language;
use tree_sitter::Node;

pub(super) fn head<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    bindings: &FileBindings,
) -> Option<Head<'source>> {
    let head = if matches!(receiver.kind(), "identifier" | "generic_name") {
        let identifier = if receiver.kind() == "generic_name" {
            scan.find_child(receiver, |node| node.kind() == "identifier")??
        } else {
            receiver
        };
        let name = scan.text(identifier)?;
        let name = name.strip_prefix('@').unwrap_or(name);
        match lexical(scan, receiver, name)? {
            Lexical::Typed(ty) => Head::typed(ty),
            Lexical::Unknown | Lexical::Initializer(_) => return None,
            Lexical::Unbound => match type_member(scan, receiver, name)? {
                Lexical::Typed(ty) => Head::typed(ty),
                Lexical::Unbound
                    if !bindings.csharp_using_static
                        && unbound_static_spelling(scan, receiver, name)? =>
                {
                    // The head is written as a type, so its arity is the written one.
                    let ty = scan.type_ref(receiver)?;
                    Head {
                        head: static_head(scan, receiver, name)?,
                        arity: ty.arity,
                    }
                }
                _ => return None,
            },
        }
    } else {
        Head::typed(declared(scan, receiver)?)
    };
    // A type parameter names no concrete type; its constraints are not followed.
    (!is_type_parameter(scan, receiver, head.head.name())?).then_some(head)
}

pub(super) fn awaited_head<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    bindings: &FileBindings,
) -> Option<Head<'source>> {
    scan.awaiting = true;
    scan.allow_short_tasks = bindings.allows_short_tasks();
    let result = head(scan, receiver, bindings);
    scan.awaiting = false;
    result.filter(|head| matches!(head.head, rhumbly_core::PathHead::Type(_)))
}

pub(super) fn is_type_parameter(
    scan: &mut Scan<'_, '_>,
    receiver: Node<'_>,
    hint: &str,
) -> Option<bool> {
    let mut current = receiver.parent();
    while let Some(node) = current {
        scan.visit()?;
        let list = scan.find_child(node, |child| child.kind() == "type_parameter_list")?;
        if let Some(list) = list {
            let source = scan.source;
            let found = scan.find_child(list, |parameter| {
                parameter.kind() == "type_parameter"
                    && parameter.named_children(&mut parameter.walk()).any(|part| {
                        part.kind() == "identifier"
                            && names::source_text(source, part)
                                .is_some_and(|candidate| binding(candidate, hint))
                    })
            })?;
            if found.is_some() {
                return Some(true);
            }
        }
        current = node.parent();
    }
    Some(false)
}

fn declared<'source>(scan: &mut Scan<'source, '_>, receiver: Node<'_>) -> Option<TypeRef<'source>> {
    match receiver.kind() {
        "object_creation_expression" => {
            scan.csharp_receiver_type(receiver.child_by_field_name("type")?)
        }
        "cast_expression" if scan.awaiting => {
            scan.csharp_receiver_type(receiver.child_by_field_name("type")?)
        }
        "as_expression" if scan.awaiting => {
            scan.csharp_receiver_type(receiver.child_by_field_name("right")?)
        }
        "member_access_expression"
            if receiver.child_by_field_name("expression")?.kind() == "this" =>
        {
            let name = scan.text(receiver.child_by_field_name("name")?)?;
            this_member(scan, receiver, name)
        }
        "invocation_expression" => services::result(scan, receiver),
        _ => None,
    }
}

fn member(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "method_declaration"
            | "constructor_declaration"
            | "local_function_statement"
            | "accessor_declaration"
            | "lambda_expression"
            | "anonymous_method_expression"
            | "destructor_declaration"
            | "operator_declaration"
            | "conversion_operator_declaration"
    )
}

/// What the enclosing members say about a simple name.
enum Lexical<'source, 'tree> {
    Typed(TypeRef<'source>),
    /// A `var` local that its declaration binds once to this expression, whose receiver path the
    /// local stands for.
    Initializer(Node<'tree>),
    /// Bound to a variable whose type the scan cannot name.
    Unknown,
    /// Not a parameter or local, so a field or property may own it.
    Unbound,
}

/// Searches members outward from the receiver. A lambda, anonymous method or local function
/// can use the parameters and locals of the members around it.
fn lexical<'source, 'tree>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'tree>,
    name: &str,
) -> Option<Lexical<'source, 'tree>> {
    let mut from = receiver;
    while let Some(owner) = scan.ancestor(from, member) {
        let lambda = matches!(
            owner.kind(),
            "lambda_expression" | "anonymous_method_expression"
        );
        if lambda {
            match lambda_parameter(scan, owner, name)? {
                LambdaParameter::Absent => {}
                LambdaParameter::Untyped => return Some(Lexical::Unknown),
                LambdaParameter::Typed(ty) => return Some(Lexical::Typed(ty)),
            }
        }
        match local(scan, owner, name, receiver.start_byte())? {
            Local::Declared(declaration) => {
                return Some(match local_type(scan, declaration) {
                    Some(ty) => Lexical::Typed(ty),
                    None => match locals::csharp_bound_once(scan, owner, declaration, name)? {
                        locals::Bound::Once(initializer) => Lexical::Initializer(initializer),
                        locals::Bound::Other => Lexical::Unknown,
                    },
                });
            }
            Local::Rebound(binding) => {
                return Some(
                    introduced_type(scan, binding).map_or(Lexical::Unknown, Lexical::Typed),
                );
            }
            Local::Absent => {}
        }
        if !lambda && let Some(parameter) = scan.parameter(owner, "name", name)? {
            return Some(match parameter.child_by_field_name("type") {
                Some(declared) => scan
                    .csharp_receiver_type(declared)
                    .map_or(Lexical::Unknown, Lexical::Typed),
                None => Lexical::Unknown,
            });
        }
        if !lambda && owner.kind() != "local_function_statement" {
            break;
        }
        from = owner;
    }
    Some(Lexical::Unbound)
}

pub(super) fn unbound_in_members(scan: &mut Scan<'_, '_>, name: Node<'_>) -> bool {
    scan.text(name)
        .and_then(|text| lexical(scan, name, text.strip_prefix('@').unwrap_or(text)))
        .is_some_and(|binding| matches!(binding, Lexical::Unbound))
}

enum LambdaParameter<'source> {
    Absent,
    /// The name is a parameter of this lambda, and its declared type cannot be named.
    Untyped,
    Typed(TypeRef<'source>),
}

/// A lambda or anonymous-method parameter hides outer bindings. A declared type is recorded
/// the same way as a method parameter. An implicit parameter has no type.
fn lambda_parameter<'source>(
    scan: &mut Scan<'source, '_>,
    lambda: Node<'_>,
    name: &str,
) -> Option<LambdaParameter<'source>> {
    if let Some(parameters) = lambda.child_by_field_name("parameters")
        && parameters.kind() == "implicit_parameter"
    {
        return Some(
            if scan
                .text(parameters)
                .is_some_and(|candidate| binding(candidate, name))
            {
                LambdaParameter::Untyped
            } else {
                LambdaParameter::Absent
            },
        );
    }
    let Some(parameter) = scan.parameter(lambda, "name", name)? else {
        return Some(LambdaParameter::Absent);
    };
    Some(match parameter.child_by_field_name("type") {
        Some(declared) => scan
            .csharp_receiver_type(declared)
            .map_or(LambdaParameter::Untyped, LambdaParameter::Typed),
        None => LambdaParameter::Untyped,
    })
}

enum Local<'tree> {
    Declared(Node<'tree>),
    /// A foreach, out, catch, or pattern binding. The node is the identifier.
    Rebound(Node<'tree>),
    Absent,
}

fn declares(scan: &Scan<'_, '_>, node: Node<'_>, name: &str) -> bool {
    node.kind() == "variable_declarator"
        && node
            .parent()
            .and_then(|parent| parent.parent())
            .is_some_and(|owner| owner.kind() != "field_declaration")
        && scan.named(node, "name", name)
}

fn local<'tree>(
    scan: &mut Scan<'_, '_>,
    member_node: Node<'tree>,
    name: &str,
    position: usize,
) -> Option<Local<'tree>> {
    let Some(body) = member_node.child_by_field_name("body") else {
        return Some(Local::Absent);
    };
    let latest = scan.earlier(body, position, skip_local_scope, |scan, node| {
        declares(scan, node, name) || visible_rebinding(scan, node, name, position)
    })?;
    Some(match latest {
        Some(node) if declares(scan, node, name) => Local::Declared(node),
        Some(node) => Local::Rebound(node),
        None => Local::Absent,
    })
}

fn visible_rebinding(scan: &Scan<'_, '_>, node: Node<'_>, name: &str, position: usize) -> bool {
    if !shadow::rebinds(scan, node, name) {
        return false;
    }
    let Some(parent) = node.parent() else {
        return false;
    };
    parent.kind() != "foreach_statement"
        || parent
            .child_by_field_name("body")
            .is_some_and(|body| body.start_byte() <= position)
}

fn skip_local_scope(node: Node<'_>, position: usize) -> bool {
    member(node)
        || matches!(
            node.kind(),
            "block"
                | "for_statement"
                | "using_statement"
                | "fixed_statement"
                | "switch_section"
                | "foreach_statement"
                | "if_statement"
                | "while_statement"
                | "catch_clause"
        ) && outside(node, position)
}

fn unbound_static_spelling(scan: &mut Scan<'_, '_>, node: Node<'_>, name: &str) -> Option<bool> {
    if !name.chars().next().is_some_and(char::is_uppercase) {
        return Some(false);
    }
    let Some(global) = scan.ancestor(node, |node| node.kind() == "global_statement") else {
        return Some(true);
    };
    let root = global.parent()?;
    let found = scan.earlier(
        root,
        node.start_byte(),
        |node, position| {
            skip_local_scope(node, position)
                || node.parent() == Some(root) && node.kind() != "global_statement"
        },
        |scan, node| declares(scan, node, name) || shadow::rebinds(scan, node, name),
    )?;
    Some(found.is_none())
}

fn binding(candidate: &str, name: &str) -> bool {
    same_binding(Language::CSharp, candidate, name)
}

/// The expression a `var` local is bound to once, when the receiver is that local.
pub(super) fn local_initializer<'tree>(
    scan: &mut Scan<'_, '_>,
    receiver: Node<'tree>,
) -> Option<Node<'tree>> {
    if receiver.kind() != "identifier" {
        return None;
    }
    let name = scan.text(receiver)?;
    match lexical(scan, receiver, name.strip_prefix('@').unwrap_or(name))? {
        Lexical::Initializer(initializer) => Some(initializer),
        _ => None,
    }
}

/// The declared type of a foreach, `out`, catch, or `is` binding. `var` stays untyped.
fn introduced_type<'source>(
    scan: &mut Scan<'source, '_>,
    name: Node<'_>,
) -> Option<TypeRef<'source>> {
    let parent = name.parent()?;
    let declared = match parent.kind() {
        "foreach_statement" if parent.child_by_field_name("left") == Some(name) => {
            parent.child_by_field_name("type")?
        }
        "declaration_expression" | "declaration_pattern" | "catch_declaration"
            if parent.child_by_field_name("name") == Some(name) =>
        {
            parent.child_by_field_name("type")?
        }
        _ => return None,
    };
    if declared.kind() == "implicit_type" {
        return None;
    }
    scan.csharp_receiver_type(declared)
}

fn local_type<'source>(scan: &mut Scan<'source, '_>, local: Node<'_>) -> Option<TypeRef<'source>> {
    let declared = local.parent()?.child_by_field_name("type")?;
    if declared.kind() == "implicit_type" {
        let initializer = scan.find_child(local, |child| {
            Some(child) != local.child_by_field_name("name")
        })??;
        let initializer = scan.unwrap_receiver(initializer)?;
        return match initializer.kind() {
            "object_creation_expression" => {
                scan.csharp_receiver_type(initializer.child_by_field_name("type")?)
            }
            "cast_expression" => {
                scan.csharp_receiver_type(initializer.child_by_field_name("type")?)
            }
            "as_expression" => scan.csharp_receiver_type(initializer.child_by_field_name("right")?),
            "invocation_expression" => services::result(scan, initializer),
            _ => None,
        };
    }
    scan.csharp_receiver_type(declared)
}

impl<'source> Scan<'source, '_> {
    fn csharp_receiver_type(&mut self, declared: Node<'_>) -> Option<TypeRef<'source>> {
        if self.text(declared) == Some("dynamic") {
            self.dynamic_receiver = true;
            return None;
        }
        if self.awaiting {
            awaited::result(self, declared)
        } else {
            self.type_ref(declared)
        }
    }
}
