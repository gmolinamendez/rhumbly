//! File-level aliases and C# evidence for disambiguating static receiver names.

use super::{Budget, csharp};
use crate::names;
use rhumbly_core::Language;
use tree_sitter::Node;

const MAX_ALIASES: usize = 1024;

#[derive(Default)]
pub(super) struct FileBindings {
    pub(super) aliases: Vec<String>,
    pub(super) csharp_using_static: bool,
    csharp_task_shadowed: bool,
}

impl FileBindings {
    pub(super) fn allows_short_tasks(&self) -> bool {
        !self.csharp_task_shadowed
    }
}

fn task_spelling(name: &str) -> bool {
    matches!(name.strip_prefix('@').unwrap_or(name), "Task" | "ValueTask")
}

/// File-wide binding evidence, or None when the scan did not finish.
pub(super) fn collect(
    language: Language,
    root: Node<'_>,
    source: &[u8],
    budget: &mut Budget,
) -> Option<FileBindings> {
    let mut bindings = FileBindings::default();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        budget.charge()?;
        if descends(language, node.kind()) {
            let mut cursor = node.walk();
            pending.extend(node.named_children(&mut cursor));
            continue;
        }
        if language == Language::CSharp {
            collect_csharp(node, source, budget, &mut bindings, &mut pending)?;
        }
        let alias = match (language, node.kind()) {
            (Language::CSharp, "using_directive") => node.child_by_field_name("name"),
            (Language::Php, "namespace_use_clause") => node.child_by_field_name("alias"),
            _ => None,
        };
        if let Some(name) = alias {
            if bindings.aliases.len() == MAX_ALIASES {
                return None;
            }
            let name = names::source_text(source, name)?;
            bindings.csharp_task_shadowed |= language == Language::CSharp && task_spelling(name);
            bindings.aliases.push(name.to_owned());
        }
    }
    Some(bindings)
}

fn collect_csharp<'tree>(
    node: Node<'tree>,
    source: &[u8],
    budget: &mut Budget,
    bindings: &mut FileBindings,
    pending: &mut Vec<Node<'tree>>,
) -> Option<()> {
    if csharp::type_owner(node) {
        bindings.csharp_task_shadowed |= node
            .child_by_field_name("name")
            .and_then(|name| names::source_text(source, name))
            .is_some_and(task_spelling);
    }
    if csharp::type_owner(node)
        && let Some(body) = node.child_by_field_name("body")
    {
        pending.push(body);
    } else if node.kind() == "using_directive" && !bindings.csharp_using_static {
        for child in node.children(&mut node.walk()) {
            budget.charge()?;
            if child.kind() == "static" {
                bindings.csharp_using_static = true;
                break;
            }
        }
    }
    Some(())
}

/// Scopes that can hold aliases or C# type declarations.
fn descends(language: Language, kind: &str) -> bool {
    match language {
        Language::CSharp => matches!(
            kind,
            "compilation_unit"
                | "namespace_declaration"
                | "file_scoped_namespace_declaration"
                | "declaration_list"
                | "preproc_if"
                | "preproc_elif"
                | "preproc_else"
        ),
        Language::Php => matches!(
            kind,
            "program"
                | "namespace_definition"
                | "compound_statement"
                | "namespace_use_declaration"
                | "namespace_use_group"
        ),
        Language::Rust
        | Language::TypeScript
        | Language::JavaScript
        | Language::Python
        | Language::Go => false,
    }
}
