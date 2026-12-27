//! Bounded, non-recursive tree walks. The input is untrusted, so depth costs heap, not stack.

use crate::names;
use std::time::{Duration, Instant};
use tree_sitter::Node;

/// Steps that one file may spend on its scan and on resolving its calls.
const FILE_STEPS: usize = 4_000_000;
const DEADLINE_INTERVAL: usize = 256;

pub(crate) type Range = (usize, usize);

pub(crate) struct Allowance {
    remaining: usize,
    started: Instant,
    timeout: Duration,
}

impl Allowance {
    pub(crate) fn new(started: Instant, timeout: Duration) -> Self {
        Self {
            remaining: FILE_STEPS,
            started,
            timeout,
        }
    }

    /// Spends one step. None when the steps or the extraction deadline ran out.
    pub(crate) fn charge(&mut self) -> Option<()> {
        self.remaining = self.remaining.checked_sub(1)?;
        if self.remaining.is_multiple_of(DEADLINE_INTERVAL)
            && self.started.elapsed() >= self.timeout
        {
            self.remaining = 0;
            return None;
        }
        Some(())
    }
}

/// The visited node and its ancestors. `Node::parent` searches from the root on every call.
pub(crate) struct Path<'tree> {
    nodes: Vec<Node<'tree>>,
    /// Positions in `nodes` of the root and of each scope.
    scopes: Vec<usize>,
}

impl<'tree> Path<'tree> {
    /// The ancestor `levels` above the visited node, which is level 0.
    pub(super) fn ancestor(&self, levels: usize) -> Option<Node<'tree>> {
        let index = self.nodes.len().checked_sub(levels + 1)?;
        self.nodes.get(index).copied()
    }

    pub(crate) fn ancestor_is(&self, levels: usize, kind: &str) -> bool {
        self.ancestor(levels)
            .is_some_and(|node| node.kind() == kind)
    }

    /// Number of ancestors of the visited node.
    pub(crate) fn depth(&self) -> usize {
        self.nodes.len().saturating_sub(1)
    }

    /// The nearest scope of these kinds around the visited node, or else the root.
    pub(super) fn enclosing(
        &self,
        kinds: &[&str],
        allowance: &mut Allowance,
    ) -> Option<Node<'tree>> {
        for scope in self.outer_scopes() {
            allowance.charge()?;
            if kinds.contains(&scope.kind()) {
                return Some(scope);
            }
        }
        self.nodes.first().copied()
    }

    /// Scopes around the visited node, nearest first.
    pub(crate) fn outer_scopes(&self) -> impl Iterator<Item = Node<'tree>> {
        self.scopes
            .iter()
            .rev()
            .filter(|&&index| index + 1 < self.nodes.len())
            .filter_map(|&index| self.nodes.get(index).copied())
    }

    fn push(&mut self, node: Node<'tree>, is_scope: bool) {
        if is_scope || self.nodes.is_empty() {
            self.scopes.push(self.nodes.len());
        }
        self.nodes.push(node);
    }

    fn pop(&mut self) {
        self.nodes.pop();
        if self.scopes.last() == Some(&self.nodes.len()) {
            self.scopes.pop();
        }
    }
}

/// Visits every node in source order. None when the allowance ran out.
pub(crate) fn walk<'tree>(
    root: Node<'tree>,
    is_scope: impl Fn(&str) -> bool,
    allowance: &mut Allowance,
    mut visit: impl FnMut(&Path<'tree>, Node<'tree>, &mut Allowance) -> Option<()>,
) -> Option<()> {
    let mut cursor = root.walk();
    let mut path = Path {
        nodes: Vec::new(),
        scopes: Vec::new(),
    };
    loop {
        allowance.charge()?;
        let node = cursor.node();
        path.push(node, is_scope(node.kind()));
        visit(&path, node, allowance)?;
        if cursor.goto_first_child() {
            continue;
        }
        path.pop();
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Some(());
            }
            path.pop();
        }
    }
}

/// What a node inside a pattern contributes to the names that the pattern binds.
pub(super) enum Step<'tree> {
    /// The node is a bound name.
    Name,
    Skip,
    /// Only this child binds.
    Into(Option<Node<'tree>>),
    /// Every child but this one binds.
    Except(Option<Node<'tree>>),
}

/// Calls `bind` with each name that a pattern binds and its byte range.
pub(super) fn bound_names<'tree>(
    pattern: Node<'tree>,
    source: &[u8],
    allowance: &mut Allowance,
    classify: impl Fn(Node<'tree>) -> Step<'tree>,
    mut bind: impl FnMut(&str, Range),
) -> Option<()> {
    let mut pending = vec![pattern];
    while let Some(node) = pending.pop() {
        allowance.charge()?;
        match classify(node) {
            Step::Name => {
                if let Some(name) = names::source_text(source, node) {
                    bind(name, range_of(node));
                }
            }
            Step::Skip => {}
            Step::Into(child) => pending.extend(child),
            Step::Except(skipped) => pending.extend(
                node.named_children(&mut node.walk())
                    .filter(|child| Some(*child) != skipped),
            ),
        }
    }
    Some(())
}

pub(crate) fn range_of(node: Node<'_>) -> Range {
    (node.start_byte(), node.end_byte())
}

pub(super) fn contains(range: Range, position: usize) -> bool {
    range.0 <= position && position < range.1
}

/// The innermost of nested ranges at a position. `items` are in the order of a source walk, so
/// the last one that starts before the position and still contains it is the innermost.
pub(super) fn innermost<'a, T>(
    items: &'a [T],
    range: impl Fn(&T) -> Range,
    position: usize,
    allowance: &mut Allowance,
) -> Option<Option<&'a T>> {
    let end = items.partition_point(|item| range(item).0 <= position);
    for item in items[..end].iter().rev() {
        allowance.charge()?;
        if position < range(item).1 {
            return Some(Some(item));
        }
    }
    Some(None)
}

pub(super) fn field_text<'source>(
    node: Node<'_>,
    field: &str,
    source: &'source [u8],
) -> Option<&'source str> {
    names::source_text(source, node.child_by_field_name(field)?)
}
