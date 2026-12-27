//! Explicit module specifiers taken from Tree-sitter nodes.
mod paths;
#[cfg(test)]
mod tests;

use rhumbly_core::{ByteRange, ExtractedImport, Language};
use tree_sitter::Node;

pub(super) const MAX_IMPORTS: usize = 1024;
pub(super) const MAX_TEXT_BYTES: usize = 1024;

pub(super) struct Collector<'a> {
    pub source: &'a [u8],
    pub facts: &'a mut Vec<ExtractedImport>,
    pub truncated: bool,
    pub depth: usize,
}

impl Collector<'_> {
    pub(super) fn visit(&mut self, language: Language, node: Node<'_>) {
        if node.has_error() {
            return;
        }
        match (language, node.kind()) {
            (Language::Rust, "use_declaration") => {
                if let Some(argument) = node.child_by_field_name("argument") {
                    self.rust_use(argument, "", self.depth.min(64));
                }
            }
            (Language::Rust, "mod_item") if node.child_by_field_name("body").is_none() => {
                if let Some(name) = node
                    .child_by_field_name("name")
                    .and_then(|name| self.normalized(name))
                {
                    self.emit(node, format!("self::{name}"), None);
                }
            }
            (Language::CSharp, "using_directive") => {
                self.path(node, last_child(node), node.child_by_field_name("name"));
            }
            (Language::Php, "namespace_use_clause") => self.php_use(node),
            (
                Language::Php,
                "require_expression"
                | "require_once_expression"
                | "include_expression"
                | "include_once_expression",
            ) => {
                self.literal(node, first_child(node), None);
            }
            (
                Language::JavaScript | Language::TypeScript,
                "import_statement" | "export_statement",
            ) => {
                self.literal(node, node.child_by_field_name("source"), script_alias(node));
            }
            (Language::JavaScript | Language::TypeScript, "call_expression") => {
                self.require(node);
            }
            (Language::Python, "import_statement" | "import_from_statement") => self.python(node),
            (Language::Go, "import_spec") => {
                self.literal(
                    node,
                    node.child_by_field_name("path"),
                    node.child_by_field_name("name"),
                );
            }
            _ => {}
        }
    }

    fn path(&mut self, node: Node<'_>, target: Option<Node<'_>>, alias: Option<Node<'_>>) {
        if let Some(target) = target.and_then(|target| self.normalized(target)) {
            self.emit(node, target, alias);
        }
    }

    fn literal(&mut self, node: Node<'_>, target: Option<Node<'_>>, alias: Option<Node<'_>>) {
        let Some(raw) = target.and_then(|target| self.text(target)) else {
            return;
        };
        let Some(quote @ ('"' | '\'' | '`')) = raw.chars().next() else {
            return;
        };
        let Some(value) = raw
            .strip_prefix(quote)
            .and_then(|raw| raw.strip_suffix(quote))
        else {
            return;
        };
        // Only unescaped literal paths are portable across the supported grammars.
        if !value.contains(['\\', '$', quote]) && !value.chars().any(char::is_control) {
            self.emit(node, value.to_owned(), alias);
        }
    }

    fn require(&mut self, node: Node<'_>) {
        if node
            .child_by_field_name("function")
            .and_then(|n| self.text(n))
            != Some("require")
        {
            return;
        }
        if let Some(args) = node
            .child_by_field_name("arguments")
            .filter(|n| n.kind() == "arguments")
            && args.named_child_count() == 1
            && let Some(value) = first_child(args).filter(|n| n.kind() == "string")
        {
            let alias = node
                .parent()
                .filter(|n| n.kind() == "variable_declarator")
                .and_then(|n| n.child_by_field_name("name"))
                .filter(|n| n.kind() == "identifier");
            self.literal(node, Some(value), alias);
        }
    }

    fn text(&self, node: Node<'_>) -> Option<&str> {
        if node.end_byte().saturating_sub(node.start_byte()) > MAX_TEXT_BYTES {
            return None;
        }
        node.utf8_text(self.source).ok().filter(|text| {
            !text
                .chars()
                .any(|character| character.is_control() && !character.is_whitespace())
        })
    }

    fn normalized(&self, node: Node<'_>) -> Option<String> {
        Some(self.text(node)?.split_whitespace().collect())
    }

    fn emit(&mut self, node: Node<'_>, target: String, alias: Option<Node<'_>>) {
        if target.is_empty() || target.len() > MAX_TEXT_BYTES {
            return;
        }
        if self.facts.len() == MAX_IMPORTS {
            self.truncated = true;
            return;
        }
        if let Ok(range) = ByteRange::new(node.start_byte() as u64, node.end_byte() as u64) {
            self.facts.push(ExtractedImport {
                target,
                alias: alias.and_then(|alias| self.normalized(alias)),
                range,
            });
        }
    }
}

fn first_child(node: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|child| !child.is_extra())
}

fn last_child(node: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|child| !child.is_extra())
        .last()
}

fn script_alias(node: Node<'_>) -> Option<Node<'_>> {
    let clause = first_child(node)?;
    match clause.kind() {
        "import_clause" => {
            let child = first_child(clause)?;
            match child.kind() {
                "identifier" => Some(child),
                "namespace_import" => first_child(child),
                _ => None,
            }
        }
        "namespace_export" => first_child(clause),
        _ => None,
    }
}
