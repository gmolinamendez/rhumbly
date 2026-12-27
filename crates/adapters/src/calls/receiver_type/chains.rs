use super::{
    Head, ReceiverTypes, Scan,
    aliases::FileBindings,
    csharp, locals, php,
    php_static::{self, Origin},
};
use rhumbly_core::{
    Language, MAX_PATH_MEMBERS, PathHead, PathMember, ReceiverPath, split_global, valid_value_type,
    with_arity,
};
use tree_sitter::Node;

pub(super) fn infer<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    bindings: &FileBindings,
) -> (Option<String>, Option<String>) {
    let direct = match scan.language {
        Language::CSharp => match await_operand(scan, receiver) {
            Some(operand) => csharp::awaited_head(scan, operand, bindings),
            None => csharp::head(scan, receiver, bindings),
        },
        Language::Php => php::infer(scan, receiver).map(|name| Head::plain(PathHead::Type(name))),
        Language::TypeScript | Language::JavaScript | Language::Python | Language::Go => {
            return (None, None);
        }
        Language::Rust => {
            super::rust::infer(scan, receiver).map(|name| Head::plain(PathHead::Type(name)))
        }
    };
    if direct.is_none()
        && scan.language == Language::Php
        && let Some(name) = php::instanceof_hint(scan, receiver)
    {
        let (bare, _) = split_global(name);
        if !is_alias(scan.language, &bindings.aliases, bare) {
            return (
                None,
                ReceiverPath::encode(PathHead::Instance(name), None, &[]),
            );
        }
    }
    if let Some(Head { head, arity }) = direct {
        if is_alias(scan.language, &bindings.aliases, head.name()) {
            return (None, None);
        }
        return match head {
            PathHead::Type(name) => (Some(with_arity(name, arity)), None),
            _ => (None, ReceiverPath::encode(head, arity, &[])),
        };
    }
    // Before `::` a value names a class only through its declared type, checked above.
    let path = if scan.language != Language::Rust && !php_static::is_scope(receiver) {
        parse(scan, receiver, bindings)
    } else {
        None
    };
    // The check names a class, so a static call that supplied the value does not make it unknown.
    if scan.language == Language::Php
        && path
            .as_deref()
            .is_none_or(|path| path.starts_with("@type:"))
        && php::is_checked(scan, receiver)
    {
        return (None, None);
    }
    if path.is_none()
        && scan.language == Language::Php
        && matches!(
            php_static::origin(scan, receiver),
            Some(Origin::Class(_) | Origin::RunTime)
        )
    {
        return (None, ReceiverPath::encode(PathHead::Unknown, None, &[]));
    }
    (None, path)
}

fn parse(scan: &mut Scan<'_, '_>, receiver: Node<'_>, bindings: &FileBindings) -> Option<String> {
    let Path { head, members } = collect(scan, receiver, bindings, MAX_PATH_MEMBERS)?;
    ReceiverPath::encode(head.head, head.arity, &members)
}

/// A head and the members that lead from it to a receiver, in source order.
struct Path<'source> {
    head: Head<'source>,
    members: Vec<PathMember<'source>>,
}

/// The path of a receiver expression, at most `capacity` members long. A local bound once to a
/// path stands for that path (C8.2), so the members written after the local extend it.
fn collect<'source>(
    scan: &mut Scan<'source, '_>,
    mut receiver: Node<'_>,
    bindings: &FileBindings,
    capacity: usize,
) -> Option<Path<'source>> {
    let mut written = Vec::new();
    let mut static_scope = false;
    loop {
        scan.visit()?;
        receiver = scan.unwrap_receiver(receiver)?;
        let operand = await_operand(scan, receiver);
        let Some(mut step) = step(scan, operand.unwrap_or(receiver)) else {
            break;
        };
        if written.len() == capacity {
            return None;
        }
        step.member.awaited = operand.is_some();
        written.push(step.member);
        receiver = step.receiver;
        static_scope = step.static_scope;
    }
    let (head, mut members) = match head_of(scan, receiver, static_scope, bindings) {
        Some(head) => {
            if written.is_empty() && await_operand(scan, receiver).is_none() {
                return None;
            }
            (head, Vec::new())
        }
        None => {
            let initializer = locals::initializer(scan, receiver)?;
            let initializer = scan.unwrap_receiver(initializer)?;
            let operand = await_operand(scan, initializer);
            if operand.is_none() && step(scan, initializer).is_none() {
                return None;
            }
            let bound = collect(scan, initializer, bindings, capacity - written.len())?;
            (bound.head, bound.members)
        }
    };
    if is_alias(scan.language, &bindings.aliases, head.head.name()) {
        return None;
    }
    members.extend(written.into_iter().rev());
    Some(Path { head, members })
}

fn await_operand<'tree>(scan: &mut Scan<'_, '_>, node: Node<'tree>) -> Option<Node<'tree>> {
    if scan.language != Language::CSharp || node.kind() != "await_expression" || node.has_error() {
        return None;
    }
    let operand = scan.find_child(node, |_| true)??;
    scan.unwrap_receiver(operand)
}

fn head_of<'source>(
    scan: &mut Scan<'source, '_>,
    receiver: Node<'_>,
    static_scope: bool,
    bindings: &FileBindings,
) -> Option<Head<'source>> {
    match scan.language {
        Language::CSharp => match await_operand(scan, receiver) {
            Some(operand) => csharp::awaited_head(scan, operand, bindings),
            None => csharp_head(scan, receiver, bindings),
        },
        Language::Php => php_head(scan, receiver, static_scope),
        Language::Rust
        | Language::TypeScript
        | Language::JavaScript
        | Language::Python
        | Language::Go => None,
    }
}

pub(super) struct Step<'source, 'tree> {
    pub(super) receiver: Node<'tree>,
    member: PathMember<'source>,
    pub(super) static_scope: bool,
}

fn step<'source, 'tree>(
    scan: &mut Scan<'source, '_>,
    node: Node<'tree>,
) -> Option<Step<'source, 'tree>> {
    match scan.language {
        Language::CSharp => csharp_step(scan, node),
        Language::Php => php_step(scan, node),
        Language::Rust
        | Language::TypeScript
        | Language::JavaScript
        | Language::Python
        | Language::Go => None,
    }
}

fn csharp_step<'source, 'tree>(
    scan: &mut Scan<'source, '_>,
    node: Node<'tree>,
) -> Option<Step<'source, 'tree>> {
    // The lookup names its result type, so the path starts there instead of at the provider.
    if csharp::services::looked_up(scan, node).is_some() {
        return None;
    }
    let call = node.kind() == "invocation_expression";
    let access = if call {
        node.child_by_field_name("function")?
    } else {
        node
    };
    let (receiver, name) = csharp_access(scan, access, call)?;
    Some(Step {
        receiver,
        member: PathMember {
            name,
            call,
            awaited: false,
        },
        static_scope: false,
    })
}

fn csharp_access<'source, 'tree>(
    scan: &mut Scan<'source, '_>,
    access: Node<'tree>,
    call: bool,
) -> Option<(Node<'tree>, &'source str)> {
    // C# indexers are properties declared with the name token `this`. A syntactic
    // subscript narrows only when that property can be found on the receiver type.
    let (receiver, name) = match access.kind() {
        "member_access_expression" => (
            access.child_by_field_name("expression")?,
            access.child_by_field_name("name")?,
        ),
        "element_access_expression" if !call => {
            return Some((access.child_by_field_name("expression")?, "this"));
        }
        "conditional_access_expression" => {
            let receiver = access.child_by_field_name("condition")?;
            let binding = scan.find_child(access, |node| node != receiver)??;
            if binding.kind() == "element_binding_expression" && !call {
                return Some((receiver, "this"));
            }
            (receiver, binding.child_by_field_name("name")?)
        }
        _ => return None,
    };
    let name = if call && name.kind() == "generic_name" {
        scan.find_child(name, |node| node.kind() == "identifier")??
    } else {
        name
    };
    (name.kind() == "identifier").then_some((receiver, scan.text(name)?))
}

pub(super) fn php_step<'source, 'tree>(
    scan: &Scan<'source, '_>,
    node: Node<'tree>,
) -> Option<Step<'source, 'tree>> {
    let (receiver_field, call) = match node.kind() {
        "member_access_expression" | "nullsafe_member_access_expression" => ("object", false),
        "member_call_expression" | "nullsafe_member_call_expression" => ("object", true),
        "scoped_call_expression" => ("scope", true),
        "scoped_property_access_expression" => ("scope", false),
        _ => return None,
    };
    let name = node.child_by_field_name("name")?;
    let static_scope = receiver_field == "scope";
    let name = if static_scope && !call && name.kind() == "variable_name" {
        scan.text(name)?.strip_prefix('$')?
    } else if super::super::php::literal_member_name(name) {
        scan.text(name)?
    } else {
        return None;
    };
    Some(Step {
        receiver: node.child_by_field_name(receiver_field)?,
        member: PathMember {
            name,
            call,
            awaited: false,
        },
        static_scope,
    })
}

fn csharp_head<'source>(
    scan: &mut Scan<'source, '_>,
    node: Node<'_>,
    bindings: &FileBindings,
) -> Option<Head<'source>> {
    if node.kind() == "this" {
        let owner = scan.ancestor(node, csharp::type_owner)?;
        return scan
            .text(owner.child_by_field_name("name")?)
            .map(|name| Head {
                head: PathHead::Type(name),
                arity: crate::type_arity::declared(owner),
            });
    }
    csharp::head(scan, node, bindings)
}

fn php_head<'source>(
    scan: &mut Scan<'source, '_>,
    node: Node<'_>,
    static_scope: bool,
) -> Option<Head<'source>> {
    if scan.text(node) == Some("$this")
        || node.kind() == "relative_scope" && scan.text(node)?.eq_ignore_ascii_case("self")
    {
        // An anonymous class has no repository type name.
        let owner = scan.ancestor(node, |node| {
            matches!(
                node.kind(),
                "class_declaration" | "trait_declaration" | "enum_declaration" | "anonymous_class"
            )
        })?;
        return scan
            .text(owner.child_by_field_name("name")?)
            .map(|name| Head::plain(PathHead::Type(name)));
    }
    if static_scope {
        return matches!(node.kind(), "name" | "qualified_name" | "relative_name").then(|| {
            scan.type_name(node)
                .map(|name| Head::plain(PathHead::Static(name)))
        })?;
    }
    php::infer(scan, node).map(|name| Head::plain(PathHead::Type(name)))
}

impl ReceiverTypes {
    pub(crate) fn value_type(&mut self, source: &[u8], mut ty: Node<'_>) -> Option<String> {
        if self.language == Language::Rust {
            return None;
        }
        let bindings = self.bindings.as_ref()?;
        let aliases = &bindings.aliases;
        let mut scan = Scan::new(source, self.language, &mut self.budget);
        scan.allow_short_tasks = bindings.allows_short_tasks();
        if ty.kind() == "ref_type" {
            ty = ty.child_by_field_name("type")?;
        }
        let awaited = if self.language == Language::CSharp
            && let Some(result) = csharp::awaited::result_node(&mut scan, ty)
        {
            ty = result;
            true
        } else {
            false
        };
        let declared = scan.type_ref(ty)?;
        let name = with_arity(declared.name, declared.arity);
        if !valid_value_type(&name)
            || is_alias(self.language, aliases, declared.name)
            || self.language == Language::CSharp
                && csharp::is_type_parameter(&mut scan, ty, declared.name)?
        {
            return None;
        }
        Some(if awaited {
            format!("@await:{name}")
        } else {
            name
        })
    }
}

fn is_alias(language: Language, aliases: &[String], name: &str) -> bool {
    aliases.iter().any(|alias| {
        super::same_binding(language, alias, name)
            || language == Language::Php && alias.eq_ignore_ascii_case(name)
    })
}
