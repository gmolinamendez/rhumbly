use super::TestMarkers;
use rhumbly_core::{ByteRange, Language};
use std::collections::BTreeMap;
use tree_sitter::Node;

impl TestMarkers<'_> {
    /// Recognizes plain, unexported top-level declarations in Rust and Go.
    pub fn private_function(&self, range: ByteRange) -> bool {
        let (Ok(start), Ok(end)) = (usize::try_from(range.start()), usize::try_from(range.end()))
        else {
            return false;
        };
        let Some(node) = self
            .tree
            .root_node()
            .named_descendant_for_byte_range(start, end)
        else {
            return false;
        };
        if node.byte_range() != (start..end) || !ordinary_declaration(node) {
            return false;
        }
        match (self.language, node.kind()) {
            (Language::Rust, "function_item") | (Language::Go, "function_declaration") => {
                node.parent()
                    .is_some_and(|parent| parent.kind() == "source_file")
                    && (self.language == Language::Rust
                        || node.child_by_field_name("name").is_some_and(|name| {
                            self.text(name)
                                .chars()
                                .next()
                                .is_some_and(|first| !first.is_uppercase())
                        }))
            }
            _ => false,
        }
    }

    /// Suggests simple private Rust imports whose binding has no other identifier spelling.
    pub fn unused_imports(&self) -> Vec<(ByteRange, String)> {
        let root = self.tree.root_node();
        if self.language != Language::Rust || root.has_error() {
            return Vec::new();
        }
        let mut identifiers = BTreeMap::new();
        let mut cursor = root.walk();
        loop {
            let node = cursor.node();
            if matches!(node.kind(), "identifier" | "type_identifier") {
                *identifiers.entry(self.text(node)).or_insert(0usize) += 1;
            }
            if cursor.goto_first_child() || cursor.goto_next_sibling() {
                continue;
            }
            while cursor.goto_parent() {
                if cursor.goto_next_sibling() {
                    break;
                }
            }
            if cursor.node() == root {
                break;
            }
        }
        root.named_children(&mut root.walk())
            .filter(|node| node.kind() == "use_declaration" && ordinary_declaration(*node))
            .filter_map(|node| {
                let argument = node.child_by_field_name("argument")?;
                let binding = match argument.kind() {
                    "identifier" => argument,
                    "scoped_identifier" => argument.child_by_field_name("name")?,
                    "use_as_clause" => argument.child_by_field_name("alias")?,
                    _ => return None,
                };
                let name = self.text(binding);
                (name != "_" && identifiers.get(name) == Some(&1)).then_some((
                    ByteRange::new(node.start_byte() as u64, node.end_byte() as u64).ok()?,
                    name.to_owned(),
                ))
            })
            .collect()
    }
}

fn ordinary_declaration(node: Node<'_>) -> bool {
    if node
        .named_children(&mut node.walk())
        .any(|child| matches!(child.kind(), "visibility_modifier" | "function_modifiers"))
    {
        return false;
    }
    let mut previous = node.prev_named_sibling();
    while let Some(sibling) = previous {
        match sibling.kind() {
            "attribute_item" => return false,
            "comment" => return false,
            "line_comment" | "block_comment" => previous = sibling.prev_named_sibling(),
            _ => break,
        }
    }
    true
}
