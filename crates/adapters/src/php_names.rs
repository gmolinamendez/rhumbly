//! Namespaces and imports of one PHP file, and the full names they give to class names.

use crate::names::{child, source_text as text};
use std::collections::BTreeMap;
use tree_sitter::Node;

/// Longest accepted namespace or imported name. Names are copied into every fact.
const MAX_NAME_BYTES: usize = 1024;
const MAX_IMPORTS: usize = 4096;

/// Work allowance of the scan that reads the names.
pub(crate) trait Allowance {
    /// Spends one step. False ends the scan and marks it incomplete.
    fn active(&mut self) -> bool;
    /// Records that a name was left out.
    fn truncate(&mut self);
}

#[derive(Default)]
pub(crate) struct Namespaces(Vec<(usize, Scope)>);

#[derive(Default)]
pub(crate) struct Scope {
    pub(crate) namespace: String,
    imports: BTreeMap<String, String>,
    local_view: bool,
}

impl Namespaces {
    pub(crate) fn read(root: Node<'_>, source: &[u8], output: &mut impl Allowance) -> Self {
        let mut scopes = vec![(0, Scope::default())];
        for node in children(root) {
            if !output.active() {
                break;
            }
            if node.kind() != "namespace_definition" {
                if let Some((_, scope)) = scopes.last_mut() {
                    scope.declaration(node, source, output);
                }
                continue;
            }
            let mut scope = Scope {
                namespace: node
                    .child_by_field_name("name")
                    .and_then(|name| text(source, name))
                    .unwrap_or_default()
                    .to_owned(),
                ..Scope::default()
            };
            if scope.namespace.len() > MAX_NAME_BYTES {
                // Every name in this file would be wrong without its namespace.
                output.truncate();
                return Self::default();
            }
            let body = node.child_by_field_name("body");
            if let Some(body) = body {
                for item in children(body) {
                    if !output.active() {
                        break;
                    }
                    scope.declaration(item, source, output);
                }
            }
            scopes.push((node.start_byte(), scope));
            if body.is_some() {
                scopes.push((node.end_byte(), Scope::default()));
            }
        }
        output.active();
        Self(scopes)
    }

    pub(crate) fn at(&self, offset: usize) -> Option<&Scope> {
        let index = self.0.partition_point(|(start, _)| *start <= offset);
        index.checked_sub(1).map(|index| &self.0[index].1)
    }
}

impl Scope {
    fn declaration(&mut self, node: Node<'_>, source: &[u8], output: &mut impl Allowance) {
        match node.kind() {
            "namespace_use_declaration" => {
                let group = node.child_by_field_name("body");
                let prefix = group
                    .and_then(|_| child(node, "namespace_name"))
                    .and_then(|name| text(source, name))
                    .unwrap_or_default();
                let kind = node
                    .child_by_field_name("type")
                    .and_then(|kind| text(source, kind));
                for clause in children(group.unwrap_or(node)) {
                    if !output.active() {
                        break;
                    }
                    self.import(clause, prefix, kind, source, output);
                }
            }
            "function_definition" => {
                self.local_view |= node
                    .child_by_field_name("name")
                    .and_then(|name| text(source, name))
                    .is_some_and(|name| name.eq_ignore_ascii_case("view"));
            }
            _ => {}
        }
    }

    fn import(
        &mut self,
        node: Node<'_>,
        prefix: &str,
        group_kind: Option<&str>,
        source: &[u8],
        output: &mut impl Allowance,
    ) {
        if node.kind() != "namespace_use_clause" || node.has_error() {
            return;
        }
        let Some(name) = children(node)
            .find(|part| matches!(part.kind(), "name" | "qualified_name"))
            .and_then(|name| text(source, name))
        else {
            return;
        };
        let alias = node
            .child_by_field_name("alias")
            .and_then(|alias| text(source, alias))
            .unwrap_or_else(|| name.rsplit('\\').next().unwrap_or(name));
        if let Some(kind) = node
            .child_by_field_name("type")
            .and_then(|kind| text(source, kind))
            .or(group_kind)
        {
            self.local_view |= kind == "function" && alias.eq_ignore_ascii_case("view");
            return;
        }
        if prefix.len() + name.len() + alias.len() > MAX_NAME_BYTES
            || self.imports.len() >= MAX_IMPORTS
        {
            output.truncate();
            return;
        }
        self.imports.insert(
            alias.to_ascii_lowercase(),
            qualify(prefix, name.trim_start_matches('\\')),
        );
    }

    pub(crate) fn resolve(&self, name: &str) -> String {
        if let Some(global) = name.strip_prefix('\\') {
            return global.to_owned();
        }
        let (first, rest) = name.split_once('\\').unwrap_or((name, ""));
        if first.eq_ignore_ascii_case("namespace") && !rest.is_empty() {
            return qualify(&self.namespace, rest);
        }
        if let Some(imported) = self.imports.get(&first.to_ascii_lowercase()) {
            return qualify(imported, rest);
        }
        qualify(&self.namespace, name)
    }

    pub(crate) fn is_view_helper(&self, name: &str) -> bool {
        name.eq_ignore_ascii_case("\\view")
            || (!self.local_view && name.eq_ignore_ascii_case("view"))
    }
}

pub(crate) fn qualify(namespace: &str, name: &str) -> String {
    match (namespace.is_empty(), name.is_empty()) {
        (true, _) => name.to_owned(),
        (_, true) => namespace.to_owned(),
        _ => format!("{namespace}\\{name}"),
    }
}

fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut cursor = node.walk();
    let children: Vec<_> = node.named_children(&mut cursor).collect();
    children.into_iter().filter(|child| !child.is_extra())
}
