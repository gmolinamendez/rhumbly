//! What the pre-pass records about the names of one file.

use super::scan::{Allowance, Range, contains, range_of};
use crate::import_names::ImportBinding;
use rhumbly_core::Language;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};
use tree_sitter::Node;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum BindingKind {
    /// Function definition starting at this byte offset.
    Function(usize),
    /// Function definition that may not take effect, such as a conditional one. It proves no call,
    /// but it is a binding of its own beside any other.
    UnprovenFunction(usize),
    /// Import binding row ordinal and statement start byte.
    Import { ordinal: u32, start: usize },
    /// Python dotted import root (`a` from `import a.b`), which shadows `def a` without
    /// conflicting with sibling `import a.c`.
    DottedImportRoot,
    /// Any other binding (local, parameter, reassignment, class, etc.).
    Other,
}

#[derive(Clone, Copy)]
pub(super) struct Binding {
    pub(super) scope: Range,
    pub(super) kind: BindingKind,
    /// Python: bound in a class body, so functions inside the class do not see it.
    pub(super) in_class: bool,
}

impl Binding {
    /// A binding that is not a function or import.
    fn other(scope: Range) -> Self {
        Self {
            scope,
            kind: BindingKind::Other,
            in_class: false,
        }
    }
}

/// An inline Rust module.
pub(super) struct Module {
    pub(super) body: Range,
    pub(super) parent: Option<Range>,
    pub(super) imports_parent: bool,
}

/// The names that one file binds.
pub(super) struct Bindings {
    pub(super) language: Language,
    /// Range of the module scope.
    pub(super) root: Range,
    /// Scripts: range of the name of the function that starts at a byte offset.
    pub(super) function_names: HashMap<usize, Range>,
    /// Python: start of each function that only declares an overload.
    pub(super) overload_stubs: HashSet<usize>,
    pub(super) names: HashMap<String, Vec<Binding>>,
    /// Number of functions, other than methods, defined with each name.
    pub(super) functions: HashMap<String, usize>,
    /// Names that have at least one import binding in this file.
    pub(super) import_names: HashSet<String>,
    /// AST node ranges produced by the import_names pass, consumed during scope collection.
    pub(super) import_nodes: HashMap<Range, ImportBinding>,
    /// Top-level nodes with a syntax error, which may hide bindings.
    pub(super) errors: Vec<Range>,
    /// Go: a name without a binding in this file belongs to the package.
    pub(super) package_names: bool,
    /// Go: a `.` import is present, leaving every `import_ordinal` in the file NULL.
    pub(super) has_dot_import: bool,
    /// Rust inline modules.
    pub(super) modules: Vec<Module>,
    /// Scopes that may hold names this file does not show, which hide the names of outer
    /// scopes: a Rust glob import, a TypeScript namespace, a JavaScript `with` statement.
    pub(super) open_scopes: Vec<Range>,
    /// Bodies of Python functions, lambdas and classes.
    pub(super) python_scopes: Vec<Range>,
    /// Python names that a function rebinds in an outer scope with `global` or `nonlocal`.
    pub(super) rebound: HashSet<String>,
    /// Python: scope and position of each `from x import *`.
    pub(super) star_imports: Vec<(Range, usize)>,
}

impl Bindings {
    pub(super) fn new(
        language: Language,
        root: Range,
        import_nodes: HashMap<Range, ImportBinding>,
    ) -> Self {
        Self {
            language,
            root,
            function_names: HashMap::new(),
            overload_stubs: HashSet::new(),
            names: HashMap::new(),
            functions: HashMap::new(),
            import_names: HashSet::new(),
            import_nodes,
            errors: Vec::new(),
            package_names: language == Language::Go,
            has_dot_import: false,
            modules: Vec::new(),
            open_scopes: Vec::new(),
            python_scopes: Vec::new(),
            rebound: HashSet::new(),
            star_imports: Vec::new(),
        }
    }

    pub(super) fn record_errors(
        &mut self,
        root: Node<'_>,
        allowance: &mut Allowance,
    ) -> Option<()> {
        for child in root.children(&mut root.walk()) {
            allowance.charge()?;
            if child.has_error() {
                self.errors.push(range_of(child));
            }
        }
        Some(())
    }

    /// `proven` is false for a definition that may not take effect, such as a conditional one.
    pub(super) fn add_function(&mut self, name: &str, scope: Range, start: usize, proven: bool) {
        let key = key(self.language, name).into_owned();
        *self.functions.entry(key).or_default() += 1;
        self.add(
            name,
            Binding {
                kind: if proven {
                    BindingKind::Function(start)
                } else {
                    BindingKind::UnprovenFunction(start)
                },
                ..Binding::other(scope)
            },
        );
    }

    pub(super) fn add_binding(&mut self, name: &str, scope: Range) {
        self.add(name, Binding::other(scope));
    }

    pub(super) fn add_class_binding(&mut self, name: &str, scope: Range) {
        self.add(
            name,
            Binding {
                in_class: true,
                ..Binding::other(scope)
            },
        );
    }

    pub(super) fn has_import_node(&self, node_range: Range) -> bool {
        self.import_nodes.contains_key(&node_range)
    }

    /// Binds `node_range` as an import row if produced by `import_names`, else as an ordinary binding.
    pub(super) fn bind_or_import(
        &mut self,
        fallback_name: &str,
        node_range: Range,
        scope: Range,
        in_class: bool,
    ) {
        if let Some(import) = self.import_nodes.get(&node_range).cloned() {
            let key_name = key(self.language, &import.name).into_owned();
            self.import_names.insert(key_name);
            self.add(
                &import.name,
                Binding {
                    scope,
                    kind: BindingKind::Import {
                        ordinal: import.ordinal,
                        start: import.start,
                    },
                    in_class,
                },
            );
            if let Some((head, _)) = import.name.split_once('.') {
                self.add(
                    head,
                    Binding {
                        scope,
                        kind: BindingKind::DottedImportRoot,
                        in_class,
                    },
                );
            }
            return;
        }
        if !fallback_name.is_empty() {
            if in_class {
                self.add_class_binding(fallback_name, scope);
            } else {
                self.add_binding(fallback_name, scope);
            }
        }
    }

    fn add(&mut self, name: &str, binding: Binding) {
        let key = key(self.language, name);
        let Some(entries) = self.names.get_mut(key.as_ref()) else {
            self.names.insert(key.into_owned(), vec![binding]);
            return;
        };
        let repeated = matches!(
            binding.kind,
            BindingKind::Other | BindingKind::DottedImportRoot
        ) && entries.last().is_some_and(|last| {
            last.kind == binding.kind
                && last.scope == binding.scope
                && last.in_class == binding.in_class
        });
        if !repeated {
            entries.push(binding);
        }
    }

    /// Marks the binding that an assignment at this position changes, or a global of that name.
    pub(super) fn add_assignment(
        &mut self,
        name: &str,
        position: usize,
        root: Range,
        allowance: &mut Allowance,
    ) -> Option<()> {
        if !self.functions.contains_key(name) && !self.import_names.contains(name) {
            return Some(());
        }
        let entries = self.names.get(name).map_or(&[][..], Vec::as_slice);
        let mut scope = root;
        for binding in entries {
            allowance.charge()?;
            if contains(binding.scope, position) && length(binding.scope) < length(scope) {
                scope = binding.scope;
            }
        }
        self.add_binding(name, scope);
        Some(())
    }
}

impl Module {
    /// Items of an outer module are visible only through `use super::*`, one level up.
    pub(super) fn sees(&self, scope: Range) -> bool {
        self.body.0 <= scope.0 && scope.1 <= self.body.1
            || self.imports_parent && self.parent == Some(scope)
    }
}

/// Ranges that contain one position are nested, so the shortest is the innermost.
pub(super) fn length(range: Range) -> usize {
    range.1.saturating_sub(range.0)
}

pub(super) fn key(language: Language, name: &str) -> Cow<'_, str> {
    match language {
        Language::Php => Cow::Owned(name.to_ascii_lowercase()),
        // `r#name` and `name` are one identifier.
        Language::Rust => Cow::Borrowed(name.strip_prefix("r#").unwrap_or(name)),
        _ => Cow::Borrowed(name),
    }
}
