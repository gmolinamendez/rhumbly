use super::{Collector, MAX_TEXT_BYTES, first_child};
use tree_sitter::Node;

impl Collector<'_> {
    pub(super) fn rust_use(&mut self, node: Node<'_>, prefix: &str, depth: usize) {
        if depth == 0 || self.truncated {
            self.truncated = true;
            return;
        }
        if node.kind() == "scoped_use_list" {
            let path = node
                .child_by_field_name("path")
                .and_then(|path| self.normalized(path));
            if let Some(list) = node.child_by_field_name("list") {
                let prefix =
                    path.map_or_else(|| prefix.to_owned(), |path| format!("{prefix}{path}::"));
                if prefix.len() <= MAX_TEXT_BYTES {
                    self.rust_use(list, &prefix, depth - 1);
                }
            }
            return;
        }
        if node.kind() == "use_list" {
            let mut cursor = node.walk();
            for child in node
                .named_children(&mut cursor)
                .filter(|child| !child.is_extra())
            {
                self.rust_use(child, prefix, depth - 1);
                if self.truncated {
                    break;
                }
            }
            return;
        }
        let path = node
            .child_by_field_name("path")
            .filter(|_| node.kind() == "use_as_clause")
            .unwrap_or(node);
        if let Some(path) = self.normalized(path) {
            let target = if path == "self" && !prefix.is_empty() {
                prefix.trim_end_matches("::").to_owned()
            } else {
                format!("{prefix}{path}")
            };
            self.emit(node, target, node.child_by_field_name("alias"));
        }
    }

    pub(super) fn python(&mut self, node: Node<'_>) {
        let module = node.child_by_field_name("module_name");
        let mut cursor = node.walk();
        let mut found = false;
        for item in node.children_by_field_name("name", &mut cursor) {
            found = true;
            let name = item.child_by_field_name("name").unwrap_or(item);
            self.path(
                item,
                module.or(Some(name)),
                item.child_by_field_name("alias"),
            );
            if self.truncated {
                return;
            }
        }
        if !found {
            self.path(node, module, None);
        }
    }

    pub(super) fn php_use(&mut self, node: Node<'_>) {
        let Some(target) = first_child(node).and_then(|child| self.normalized(child)) else {
            return;
        };
        let prefix = node
            .parent()
            .filter(|parent| parent.kind() == "namespace_use_group")
            .and_then(|group| group.parent())
            .and_then(first_child)
            .filter(|child| child.kind() == "namespace_name")
            .and_then(|prefix| self.normalized(prefix));
        let target = prefix.map_or_else(
            || target.trim_start_matches('\\').to_owned(),
            |prefix| format!("{}\\{target}", prefix.trim_start_matches('\\')),
        );
        self.emit(node, target, node.child_by_field_name("alias"));
    }
}
