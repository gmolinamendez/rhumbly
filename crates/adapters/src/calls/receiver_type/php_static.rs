//! PHP static calls: the class a file writes, and receivers whose class it cannot say.

use super::{Budget, ReceiverTypes, Scan, chains::php_step, locals};
use crate::{
    names,
    php_names::{Allowance, Namespaces},
};
use rhumbly_core::valid_class_name;
use tree_sitter::Node;

/// Locals followed from a receiver back to the expression that decides its class.
const MAX_LOCALS: usize = 4;

struct Names<'budget> {
    budget: &'budget mut Budget,
    complete: bool,
}

impl Allowance for Names<'_> {
    fn active(&mut self) -> bool {
        self.complete &= self.budget.charge().is_some();
        self.complete
    }

    fn truncate(&mut self) {
        self.complete = false;
    }
}

/// The namespaces and imports of the file, or None when they could not all be read.
pub(super) fn namespaces(root: Node<'_>, source: &[u8], budget: &mut Budget) -> Option<Namespaces> {
    let mut names = Names {
        budget,
        complete: true,
    };
    let namespaces = Namespaces::read(root, source, &mut names);
    names.complete.then_some(namespaces)
}

impl ReceiverTypes {
    /// The full name of the class written before `::`, either directly or at the start of the
    /// chain that ends in the receiver.
    pub(crate) fn written_class(&mut self, source: &[u8], receiver: Node<'_>) -> Option<String> {
        let class = if class_name(receiver) {
            is_scope(receiver).then_some(receiver)?
        } else {
            let mut scan = Scan::new(source, self.language, &mut self.budget);
            match origin(&mut scan, receiver)? {
                Origin::Class(class) => class,
                Origin::RunTime | Origin::Other => return None,
            }
        };
        if class.has_error() {
            return None;
        }
        let scope = self.php_namespaces.as_ref()?.at(class.start_byte())?;
        let name = scope.resolve(names::source_text(source, class)?);
        valid_class_name(&name).then_some(name)
    }
}

/// What decides the class of a receiver, as far as its own function says.
pub(super) enum Origin<'tree> {
    /// A static call on this written class name.
    Class(Node<'tree>),
    /// A class chosen at run time: `$class::make()` or `(new $class)`.
    RunTime,
    Other,
}

pub(super) fn origin<'tree>(
    scan: &mut Scan<'_, '_>,
    receiver: Node<'tree>,
) -> Option<Origin<'tree>> {
    let mut node = receiver;
    let mut static_scope = is_scope(node);
    let mut locals_left = MAX_LOCALS;
    loop {
        scan.visit()?;
        node = scan.unwrap_receiver(node)?;
        if static_scope {
            return Some(if class_name(node) {
                Origin::Class(node)
            } else if node.kind() == "relative_scope" || states_class(scan, node) {
                Origin::Other
            } else {
                Origin::RunTime
            });
        }
        if let Some(step) = php_step(scan, node) {
            node = step.receiver;
            static_scope = step.static_scope;
            continue;
        }
        match node.kind() {
            "object_creation_expression" => {
                let class = scan.find_child(node, |_| true)??;
                let known = class_name(class)
                    || class.kind() == "anonymous_class"
                    || states_class(scan, class);
                return Some(if known {
                    Origin::Other
                } else {
                    Origin::RunTime
                });
            }
            "variable_name" if locals_left > 0 => {
                locals_left -= 1;
                node = locals::initializer(scan, node)?;
            }
            _ => return Some(Origin::Other),
        }
    }
}

/// Whether a variable is bound once to `Name::class`, a string or `$this`, which say the class.
fn states_class(scan: &mut Scan<'_, '_>, node: Node<'_>) -> bool {
    node.kind() == "variable_name"
        && locals::initializer(scan, node).is_some_and(|value| {
            matches!(
                value.kind(),
                "class_constant_access_expression" | "string" | "encapsed_string"
            ) || scan.text(value) == Some("$this")
        })
}

/// Whether the node is written before `::`, with or without parentheses.
pub(super) fn is_scope(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        if parent.kind() != "parenthesized_expression" {
            return parent.child_by_field_name("scope") == Some(node);
        }
        node = parent;
    }
    false
}

fn class_name(node: Node<'_>) -> bool {
    matches!(node.kind(), "name" | "qualified_name" | "relative_name")
}
