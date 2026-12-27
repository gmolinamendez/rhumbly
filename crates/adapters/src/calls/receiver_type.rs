//! Bounded, file-local type hints from receiver syntax and declarations.

mod aliases;
mod chains;
mod csharp;
mod go;
mod locals;
mod php;
mod php_assigned;
mod php_container;
mod php_static;
mod rust;
mod script;
mod shadow;
mod type_name;

pub(crate) use type_name::type_name;

use crate::{names, php_names::Namespaces, walk::go::GoTypeName};
use rhumbly_core::{Language, PathHead};
use std::time::{Duration, Instant};
use tree_sitter::Node;
use type_name::TypeRef;

/// A path head with the generic arity it is written with.
#[derive(Clone, Copy)]
struct Head<'source> {
    head: PathHead<'source>,
    arity: Option<u8>,
}

impl<'source> Head<'source> {
    fn typed(ty: TypeRef<'source>) -> Self {
        Self {
            head: PathHead::Type(ty.name),
            arity: ty.arity,
        }
    }

    /// A head from a language that records no arity.
    fn plain(head: PathHead<'source>) -> Self {
        Self { head, arity: None }
    }
}

/// Nodes one receiver may visit.
const RECEIVER_NODES: usize = 10_000;
/// Nodes all receivers of one file may visit together.
const FILE_NODES: usize = 2_000_000;
const DEADLINE_INTERVAL: usize = 256;

/// Scan allowance shared by the receivers of one file. Exhaustion or the extraction deadline
/// ends hinting for the rest of the file.
pub(super) struct Budget {
    remaining: usize,
    locals: locals::Memo,
    visits: usize,
    started: Instant,
    timeout: Duration,
}

impl Budget {
    fn new(remaining: usize, started: Instant, timeout: Duration) -> Self {
        Self {
            remaining,
            locals: locals::Memo::default(),
            visits: 0,
            started,
            timeout,
        }
    }

    fn charge(&mut self) -> Option<()> {
        self.remaining = self.remaining.checked_sub(1)?;
        self.visits += 1;
        if self.visits.is_multiple_of(DEADLINE_INTERVAL) && self.started.elapsed() >= self.timeout {
            self.remaining = 0;
            return None;
        }
        Some(())
    }
}

/// Receiver type hints for one file.
pub(crate) struct ReceiverTypes {
    pub(super) language: Language,
    budget: Budget,
    bindings: Option<aliases::FileBindings>,
    php_namespaces: Option<Namespaces>,
    /// Nodes the untyped-property assignment scan may still visit in this file.
    assigned_property_nodes: usize,
}

impl ReceiverTypes {
    pub(crate) fn new(
        language: Language,
        root: Node<'_>,
        source: &[u8],
        started: Instant,
        timeout: Duration,
    ) -> Self {
        let mut budget = Budget::new(FILE_NODES, started, timeout);
        let bindings = aliases::collect(language, root, source, &mut budget);
        let php_namespaces = (language == Language::Php)
            .then(|| php_static::namespaces(root, source, &mut budget))
            .flatten();
        Self {
            language,
            budget,
            bindings,
            php_namespaces,
            assigned_property_nodes: php_assigned::NODE_ALLOWANCE,
        }
    }

    /// Type of an untyped PHP property assigned once from the constructor.
    ///
    /// A declared type, including one the value-type rules reject, is not replaced.
    pub(crate) fn assigned_property_type(
        &mut self,
        source: &[u8],
        declaration: Node<'_>,
        name: &str,
    ) -> Option<String> {
        if self.language != Language::Php {
            return None;
        }
        let ty =
            php_assigned::type_node(source, declaration, name, &mut self.assigned_property_nodes)?;
        self.value_type(source, ty)
    }

    pub(crate) fn infer_macro_receiver(
        &mut self,
        source: &[u8],
        anchor: Node<'_>,
        payload: &[u8],
        receiver: Node<'_>,
    ) -> Option<String> {
        if receiver.kind() != "identifier" {
            return None;
        }
        let name = names::source_text(payload, receiver)?;
        let mut scan = Scan::new(source, Language::Rust, &mut self.budget);
        rust::macro_variable(&mut scan, anchor, name).map(str::to_owned)
    }

    /// Whether no parameter or local of the enclosing C# members binds this name.
    pub(super) fn unbound_in_members(&mut self, source: &[u8], name: Node<'_>) -> bool {
        let mut scan = Scan::new(source, self.language, &mut self.budget);
        csharp::unbound_in_members(&mut scan, name)
    }

    /// Package-qualified receiver type `(package, type_name, type_pos)` for a Go call receiver.
    pub(crate) fn infer_go_qualified<'source>(
        &mut self,
        source: &'source [u8],
        receiver: Node<'_>,
    ) -> Option<(&'source str, &'source str, usize)> {
        if self.language != Language::Go {
            return None;
        }
        let mut scan = Scan::new(source, self.language, &mut self.budget);
        match go::infer(&mut scan, receiver) {
            Some(GoTypeName::Qualified { package, name, pos }) => Some((package, name, pos)),
            _ => None,
        }
    }

    /// The existing direct receiver type and the optional encoded path.
    pub(super) fn infer(
        &mut self,
        source: &[u8],
        receiver: Node<'_>,
    ) -> (Option<String>, Option<String>, bool) {
        if self.language == Language::Go {
            let mut scan = Scan::new(source, self.language, &mut self.budget);
            return (
                match go::infer(&mut scan, receiver) {
                    Some(GoTypeName::Local(name)) => Some(name.to_owned()),
                    _ => None,
                },
                None,
                false,
            );
        }
        let Some(bindings) = self.bindings.as_ref() else {
            return (None, None, false);
        };
        let mut scan = Scan::new(source, self.language, &mut self.budget);
        if matches!(
            self.language,
            Language::TypeScript | Language::JavaScript | Language::Python
        ) {
            return (
                script::infer(&mut scan, receiver).map(str::to_owned),
                None,
                false,
            );
        }
        let Some(receiver) = scan.unwrap_receiver(receiver) else {
            return (None, None, false);
        };
        let (direct, path) = chains::infer(&mut scan, receiver, bindings);
        (direct, path, scan.dynamic_receiver)
    }
}

struct Scan<'source, 'budget> {
    source: &'source [u8],
    language: Language,
    remaining: usize,
    dynamic_receiver: bool,
    awaiting: bool,
    allow_short_tasks: bool,
    budget: &'budget mut Budget,
}

impl<'source, 'budget> Scan<'source, 'budget> {
    fn new(source: &'source [u8], language: Language, budget: &'budget mut Budget) -> Self {
        Self {
            source,
            language,
            remaining: RECEIVER_NODES,
            dynamic_receiver: false,
            awaiting: false,
            allow_short_tasks: false,
            budget,
        }
    }

    fn visit(&mut self) -> Option<()> {
        self.remaining = self.remaining.checked_sub(1)?;
        self.budget.charge()
    }

    fn text(&self, node: Node<'_>) -> Option<&'source str> {
        names::source_text(self.source, node)
    }

    fn unwrap_receiver<'tree>(&mut self, mut node: Node<'tree>) -> Option<Node<'tree>> {
        while node.kind() == "parenthesized_expression"
            || self.language == Language::CSharp
                && node.kind() == "postfix_unary_expression"
                && node.child(node.child_count().checked_sub(1)?)?.kind() == "!"
        {
            node = self.find_child(node, |_| true)??;
        }
        Some(node)
    }

    // Nested Option distinguishes an exhausted scan from a missing declaration.
    fn find_child<'tree>(
        &mut self,
        node: Node<'tree>,
        mut matches: impl FnMut(Node<'tree>) -> bool,
    ) -> Option<Option<Node<'tree>>> {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit()?;
            if child.is_named() && !child.is_extra() && matches(child) {
                return Some(Some(child));
            }
        }
        Some(None)
    }

    fn ancestor<'tree>(
        &mut self,
        node: Node<'tree>,
        matches: impl Fn(Node<'tree>) -> bool,
    ) -> Option<Node<'tree>> {
        let mut current = node.parent();
        while let Some(parent) = current {
            self.visit()?;
            if matches(parent) {
                return Some(parent);
            }
            current = parent.parent();
        }
        None
    }

    fn named(&self, node: Node<'_>, field: &str, name: &str) -> bool {
        node.child_by_field_name(field)
            .and_then(|node| self.text(node))
            .is_some_and(|candidate| same_binding(self.language, candidate, name))
    }

    fn parameter<'tree>(
        &mut self,
        member: Node<'tree>,
        field: &str,
        name: &str,
    ) -> Option<Option<Node<'tree>>> {
        let Some(list) = member.child_by_field_name("parameters") else {
            return Some(None);
        };
        let (source, language) = (self.source, self.language);
        self.find_child(list, |parameter| {
            let name_node = if language == Language::Php {
                names::php_parameter_name(parameter)
            } else {
                parameter.child_by_field_name(field)
            };
            name_node
                .and_then(|node| names::source_text(source, node))
                .is_some_and(|candidate| same_binding(language, candidate, name))
        })
    }

    /// Last matching declaration before the receiver. Scope boundaries that do not
    /// enclose the receiver are skipped, as are nested member bodies.
    fn earlier<'tree>(
        &mut self,
        body: Node<'tree>,
        position: usize,
        skip: impl Fn(Node<'tree>, usize) -> bool,
        binding: impl FnMut(&Self, Node<'tree>) -> bool,
    ) -> Option<Option<Node<'tree>>> {
        let mut all = self.all_earlier(body, position, skip, binding, 1)?;
        Some(all.pop())
    }

    /// Every matching declaration before the receiver in source order, same scope rules as
    /// `earlier`. The last `keep` matches are returned; None when the scan is exhausted.
    fn all_earlier<'tree>(
        &mut self,
        body: Node<'tree>,
        position: usize,
        skip: impl Fn(Node<'tree>, usize) -> bool,
        mut binding: impl FnMut(&Self, Node<'tree>) -> bool,
        keep: usize,
    ) -> Option<Vec<Node<'tree>>> {
        let mut cursor = body.walk();
        let mut found = std::collections::VecDeque::new();
        loop {
            self.visit()?;
            let node = cursor.node();
            if node.start_byte() >= position {
                return Some(found.into());
            }
            if binding(self, node) && node.end_byte() <= position {
                if found.len() == keep {
                    found.pop_front();
                }
                found.push_back(node);
            }
            if (node == body || !skip(node, position)) && cursor.goto_first_child() {
                continue;
            }
            if node == body {
                return Some(found.into());
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() || cursor.node() == body {
                    return Some(found.into());
                }
            }
        }
    }
}

fn same_binding(language: Language, left: &str, right: &str) -> bool {
    if language == Language::CSharp {
        left.strip_prefix('@').unwrap_or(left) == right.strip_prefix('@').unwrap_or(right)
    } else {
        left == right
    }
}

fn outside(node: Node<'_>, position: usize) -> bool {
    node.end_byte() <= position
}
