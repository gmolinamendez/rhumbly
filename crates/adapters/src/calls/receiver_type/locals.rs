//! Locals bound exactly once to a receiver path: C# `var x = a.B.C()` and PHP `$x = $this->m()`.
//!
//! The scan only finds the initializer. The caller turns it into a path and joins the call's own
//! members to it, so every rule that holds for a written chain holds for the local too.

mod facts;

use super::{Scan, csharp, php};
use facts::{Binding, PhpFacts};
use rhumbly_core::Language;
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};
use tree_sitter::Node;

pub(super) use facts::Allowance;

/// Per-file results of the body walks, keyed by the body's node id, and their allowance.
#[derive(Default)]
pub(super) struct Memo {
    allowance: Allowance,
    php: HashMap<usize, Option<Rc<PhpFacts>>>,
    csharp: HashMap<usize, Option<Rc<HashSet<String>>>>,
}

impl Memo {
    fn php(&mut self, source: &[u8], body: Node<'_>) -> Option<Rc<PhpFacts>> {
        if let Some(known) = self.php.get(&body.id()) {
            return known.clone();
        }
        let facts = facts::php(&mut self.allowance, source, body).map(Rc::new);
        self.php.insert(body.id(), facts.clone());
        facts
    }

    fn csharp(&mut self, source: &[u8], body: Node<'_>) -> Option<Rc<HashSet<String>>> {
        if let Some(known) = self.csharp.get(&body.id()) {
            return known.clone();
        }
        let assigned = facts::csharp(&mut self.allowance, source, body).map(Rc::new);
        self.csharp.insert(body.id(), assigned.clone());
        assigned
    }
}

/// The expression a local variable is bound to, when that is its only binding in the member.
pub(super) fn initializer<'tree>(
    scan: &mut Scan<'_, '_>,
    receiver: Node<'tree>,
) -> Option<Node<'tree>> {
    match scan.language {
        Language::CSharp => csharp::local_initializer(scan, receiver),
        Language::Php => php_initializer(scan, receiver),
        Language::Rust
        | Language::TypeScript
        | Language::JavaScript
        | Language::Python
        | Language::Go => None,
    }
}

/// What a C# `var` declaration binds.
pub(super) enum Bound<'tree> {
    /// The local's only binding in the member, with its initializer.
    Once(Node<'tree>),
    /// Anything else: not `var`, a creation expression, or assigned again.
    Other,
}

/// The initializer of a `var` local that nothing else in the member assigns. None when the
/// locals allowance ran out, which leaves no hint.
pub(super) fn csharp_bound_once<'tree>(
    scan: &mut Scan<'_, '_>,
    member_node: Node<'tree>,
    declaration: Node<'tree>,
    name: &str,
) -> Option<Bound<'tree>> {
    let implicit = declaration
        .parent()
        .and_then(|parent| parent.child_by_field_name("type"))
        .is_some_and(|declared| declared.kind() == "implicit_type");
    let Some(body) = member_node.child_by_field_name("body").filter(|_| implicit) else {
        return Some(Bound::Other);
    };
    let declared_name = declaration.child_by_field_name("name");
    let Some(initializer) = scan.find_child(declaration, |child| Some(child) != declared_name)?
    else {
        return Some(Bound::Other);
    };
    if initializer.kind() == "object_creation_expression" {
        return Some(Bound::Other);
    }
    let assigned = scan.budget.locals.csharp(scan.source, body)?;
    Some(
        if assigned.contains(name.strip_prefix('@').unwrap_or(name)) {
            Bound::Other
        } else {
            Bound::Once(initializer)
        },
    )
}

/// `$x = <expression>;` is the only binding of `$x` in the function, is a plain statement of a
/// block that holds the receiver, and comes before it. Parameters, closure captures, by-reference
/// and compound assignments, a bare `$x` passed as an argument in between (it may be a by-reference
/// parameter), dynamic variable access and every rebinding form of the scan leave nothing.
fn php_initializer<'tree>(scan: &mut Scan<'_, '_>, receiver: Node<'tree>) -> Option<Node<'tree>> {
    if receiver.kind() != "variable_name" {
        return None;
    }
    let name = scan.text(receiver)?;
    let owner = scan.ancestor(receiver, php::member)?;
    if name == "$this"
        || scan.parameter(owner, "name", name)?.is_some()
        || captures(scan, owner, name)?
    {
        return None;
    }
    let body = owner.child_by_field_name("body")?;
    let facts = scan.budget.locals.php(scan.source, body)?;
    let usage = facts.names.get(name).filter(|_| !facts.dynamic_scope)?;
    let [
        Binding::Statement {
            assignment,
            right,
            block,
        },
    ] = usage.bindings.as_slice()
    else {
        return None;
    };
    let (start, end) = (receiver.start_byte(), receiver.end_byte());
    (assignment.1 <= start
        && block.0 <= start
        && end <= block.1
        && !usage
            .arguments
            .iter()
            .any(|&(from, to)| from >= assignment.1 && to <= start))
    .then(|| right.find(body))?
}

/// Whether the function body is free of the forms that can rebind variables behind the scan's back
/// (`$$name`, `extract`, `parse_str`, `eval`, `include`, `require`). None when the allowance ran out.
pub(super) fn php_scope_is_static(scan: &mut Scan<'_, '_>, body: Node<'_>) -> Option<bool> {
    Some(!scan.budget.locals.php(scan.source, body)?.dynamic_scope)
}

/// Whether a bare `$name` is a call argument within `[from, to)` of the body, where a
/// by-reference parameter could rebind it. None when the allowance ran out.
pub(super) fn php_argument_between(
    scan: &mut Scan<'_, '_>,
    body: Node<'_>,
    name: &str,
    (from, to): (usize, usize),
) -> Option<bool> {
    let facts = scan.budget.locals.php(scan.source, body)?;
    Some(facts.names.get(name).is_some_and(|usage| {
        usage
            .arguments
            .iter()
            .any(|&(start, end)| start >= from && end <= to)
    }))
}

/// A closure that lists the variable in its `use` clause binds it from the enclosing function.
fn captures(scan: &mut Scan<'_, '_>, owner: Node<'_>, name: &str) -> Option<bool> {
    let Some(clause) = scan.find_child(owner, |child| {
        child.kind() == "anonymous_function_use_clause"
    })?
    else {
        return Some(false);
    };
    let source = scan.source;
    let found = scan.find_child(clause, |child| {
        crate::names::source_text(source, child)
            .is_some_and(|text| text.trim_start_matches('&').trim() == name)
    })?;
    Some(found.is_some())
}
