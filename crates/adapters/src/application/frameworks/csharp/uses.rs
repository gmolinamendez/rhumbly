//! Every use of a builder method's name. A prefix is trusted only when all callers are known, so
//! a use that cannot be read as a call is reported too.

use super::super::{argument, child, children, text};
use super::{
    groups,
    links::{ancestors, has_modifier, is_method, is_type, named, parse},
};
use crate::application::routes::{BuilderCall, Callee, Usings};
use std::{collections::BTreeSet, ops::Range, time::Instant};
use tree_sitter::Node;

#[derive(Default)]
pub(crate) struct Uses {
    pub(crate) calls: Vec<BuilderCall>,
    /// Requested names written inside a syntax error.
    pub(crate) damaged: BTreeSet<String>,
    pub(crate) usings: Usings,
    pub(crate) global_usings: Usings,
}

/// Uses kept from one file. More make the file unreadable.
const MAX_USES: usize = 10_000;
const MAX_USE_BYTES: usize = 8 << 20;
/// Arguments read from one call. A longer call passes no known builder.
const MAX_ARGUMENTS: usize = 32;

/// The words written in a piece of source, in any context. Only whitespace, a byte order mark and
/// ASCII punctuation separate them, so a name with combining marks stays whole.
pub(crate) fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| {
        character.is_whitespace()
            || character == '\u{feff}'
            || character.is_ascii() && character != '_' && !character.is_ascii_alphanumeric()
    })
}

/// Whether the source may hold a `global using` directive. Generated code often writes the
/// `global::` qualifier, which is not one.
pub(crate) fn may_use_globally(text: &str) -> bool {
    text.match_indices("global").any(|(at, word)| {
        let after = &text[at + word.len()..];
        !after.trim_start().starts_with("::")
    })
}

/// A requested method declared in this file and the scope that sees it.
struct Declared<'a> {
    name: &'a str,
    local: bool,
    scope: Range<usize>,
}

/// None when the file could not be read before the deadline.
pub(crate) fn uses(source: &[u8], names: &BTreeSet<String>, deadline: Instant) -> Option<Uses> {
    let tree = parse(source, deadline)?;
    let root = tree.root_node();
    let mut found = Uses::default();
    let mut methods = Vec::new();
    for node in groups::walk(root) {
        if Instant::now() >= deadline {
            return None;
        }
        if is_method(node) {
            methods.extend(declared(node, names, source));
        }
    }
    let mut damaged_to = 0;
    let mut kept = 0;
    for node in groups::walk(root) {
        if Instant::now() >= deadline || found.calls.len() > MAX_USES || kept > MAX_USE_BYTES {
            return None;
        }
        if node.is_error() {
            // An error inside one that was already read adds nothing.
            if node.end_byte() > damaged_to {
                damaged_to = node.end_byte();
                let written =
                    String::from_utf8_lossy(source.get(node.byte_range()).unwrap_or_default());
                let damaged = words(&written).filter(|word| names.contains(*word));
                found.damaged.extend(damaged.map(str::to_owned));
            }
        } else if node.kind() == "using_directive" {
            using(node, source, &mut found);
        } else if node.kind() == "identifier"
            && let Some(name) = text(node, source)
            && names.contains(name.strip_prefix('@').unwrap_or(name))
            && let Some(call) = name_use(node, &methods, source)
        {
            kept += call.retained_bytes();
            found.calls.push(call);
        }
    }
    Some(found)
}

fn declared<'a>(
    method: Node<'_>,
    names: &BTreeSet<String>,
    source: &'a [u8],
) -> Option<Declared<'a>> {
    let name = named(method, source).filter(|name| names.contains(*name))?;
    let local = method.kind() == "local_function_statement";
    let scope = ancestors(method).find(|node| {
        if local {
            matches!(node.kind(), "block" | "compilation_unit")
        } else {
            is_type(*node)
        }
    })?;
    Some(Declared {
        name,
        local,
        scope: scope.byte_range(),
    })
}

fn using(node: Node<'_>, source: &[u8], found: &mut Uses) {
    let alias = node.child_by_field_name("name");
    let Some(target) = children(node)
        .filter(|child| Some(*child) != alias)
        .last()
        .and_then(|target| last_name(target, source))
    else {
        return;
    };
    let mut cursor = node.walk();
    let keywords: Vec<_> = node
        .children(&mut cursor)
        .filter_map(|child| text(child, source))
        .collect();
    let usings = if keywords.contains(&"global") {
        &mut found.global_usings
    } else {
        &mut found.usings
    };
    if let Some(alias) = alias.and_then(|alias| text(alias, source)) {
        usings.aliases.insert(alias.to_owned(), target.to_owned());
    } else if keywords.contains(&"static") {
        usings.statics.insert(target.to_owned());
    }
}

/// The last name of a written type or member path.
fn last_name<'a>(node: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    let name = match node.kind() {
        "identifier" => node,
        "generic_name" => child(node, "identifier")?,
        "qualified_name" | "alias_qualified_name" | "member_access_expression" => {
            return last_name(node.child_by_field_name("name")?, source);
        }
        _ => return None,
    };
    text(name, source)
}

/// None for the name of a declaration, which uses nothing.
fn name_use(identifier: Node<'_>, declared: &[Declared<'_>], source: &[u8]) -> Option<BuilderCall> {
    let method = text(identifier, source)?.trim_start_matches('@');
    let mut function = identifier;
    let mut receiver = None;
    let mut parent = identifier.parent()?;
    if parent.kind() == "generic_name" {
        function = parent;
        parent = parent.parent()?;
    }
    let is_name = parent.child_by_field_name("name") == Some(function);
    match parent.kind() {
        "member_access_expression" if is_name => {
            receiver = parent.child_by_field_name("expression");
            function = parent;
        }
        "member_binding_expression" if is_name => {
            function = parent.parent()?;
            receiver = function.child_by_field_name("condition");
        }
        "qualified_name" | "alias_qualified_name" => {}
        _ if is_name => return None,
        _ => {}
    }
    let arguments: Vec<_> = function
        .parent()
        .filter(|call| {
            call.kind() == "invocation_expression"
                && call.child_by_field_name("function") == Some(function)
        })
        .and_then(|call| call.child_by_field_name("arguments"))
        .into_iter()
        .flat_map(children)
        .collect();
    let called = function.parent().is_some_and(|call| {
        call.kind() == "invocation_expression"
            && call.child_by_field_name("function") == Some(function)
    });
    let arguments = if arguments.len() > MAX_ARGUMENTS {
        Vec::new()
    } else {
        arguments
    };
    let by_name = arguments
        .iter()
        .any(|argument| argument.child_by_field_name("name").is_some());
    Some(BuilderCall {
        method: method.to_owned(),
        callee: callee(function, receiver, method, declared, source),
        receiver: receiver
            .filter(|_| called)
            .and_then(|receiver| groups::builder(receiver, source)),
        arguments: arguments
            .into_iter()
            .map(|node| {
                argument(node)
                    .filter(|_| !by_name)
                    .and_then(|value| groups::builder(value, source))
            })
            .collect(),
        span: if called {
            function.parent().unwrap_or(function).byte_range()
        } else {
            function.byte_range()
        },
    })
}

fn callee(
    function: Node<'_>,
    receiver: Option<Node<'_>>,
    method: &str,
    declared: &[Declared<'_>],
    source: &[u8],
) -> Callee {
    let base = receiver.is_some_and(|receiver| receiver.kind() == "base");
    if let Some(receiver) = receiver.filter(|node| !base && node.kind() != "this") {
        return last_name(receiver, source)
            .map_or(Callee::Value, |name| Callee::Named(name.to_owned()));
    }
    let types: Vec<_> = ancestors(function).filter(|node| is_type(*node)).collect();
    let visible = |local: bool| {
        declared.iter().any(|other| {
            other.name == method
                && other.local == local
                && other.scope.contains(&function.start_byte())
        })
    };
    Callee::Unqualified {
        local: receiver.is_none() && visible(true),
        own: !base && visible(false),
        inherits: base
            || types.iter().any(|node| {
                child(*node, "base_list").is_some() || has_modifier(*node, source, "partial")
            }),
        owners: if base {
            Vec::new()
        } else {
            types
                .iter()
                .filter_map(|node| named(*node, source).map(str::to_owned))
                .collect()
        },
    }
}
