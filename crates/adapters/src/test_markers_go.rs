use crate::names;
use tree_sitter::Node;

pub(super) fn has(source: &[u8], node: Node<'_>) -> bool {
    node.kind() == "function_declaration"
        && node
            .child_by_field_name("name")
            .and_then(|name| names::source_text(source, name))
            .is_some_and(|name| {
                ["Test", "Benchmark", "Fuzz", "Example"]
                    .into_iter()
                    .any(|prefix| {
                        name.strip_prefix(prefix).is_some_and(|suffix| {
                            suffix
                                .chars()
                                .next()
                                .is_none_or(|first| !first.is_lowercase())
                        })
                    })
            })
}
