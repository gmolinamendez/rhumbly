//! Ties each local export row to the one declaration that its name keeps at run time.

use super::{
    PlainScopes,
    bindings::{Binding, BindingKind},
};
use crate::import_names::ExtractedImportNames;
use rhumbly_core::{ByteRange, ExtractedImportName, Language, MAX_IMPORT_NAMES};
use std::collections::{BTreeSet, HashMap, HashSet};
use tree_sitter::Node;

impl PlainScopes {
    /// A linkable row gets the range of the name in its function declaration. A name that the
    /// module binds again gets a second row, which makes it ambiguous. A row without a
    /// declaration covers the whole file, so no definition can match it.
    pub(crate) fn settle_exports(
        &self,
        language: Language,
        root: Node<'_>,
        extracted: &mut ExtractedImportNames,
    ) {
        let module = matches!(
            language,
            Language::TypeScript | Language::JavaScript | Language::Python
        )
        .then(|| crate::import_names::node_range(root))
        .flatten();
        let Some(whole_file) = module else {
            return;
        };
        if !self.complete {
            extracted.complete = false;
            return;
        }
        let conflicts = if language == Language::Python {
            self.python_conflicts(&extracted.rows)
        } else {
            self.script_conflicts(&mut extracted.rows)
        };
        for name in conflicts {
            if extracted.rows.len() >= MAX_IMPORT_NAMES {
                extracted.complete = false;
                return;
            }
            extracted.rows.push(unlinkable(name, whole_file));
        }
    }

    /// Exported names whose declaration another binding of the module replaces.
    fn script_conflicts(&self, rows: &mut [ExtractedImportName]) -> Vec<String> {
        let mut conflicts = self.rebound_reexports(rows);
        for row in rows.iter_mut().filter(|row| row.module.is_none()) {
            let Some(exported) = &row.exported else {
                continue;
            };
            match self.module_bindings(&row.imported)[..] {
                [] => {}
                [binding] => {
                    if let Some(range) = self.declared_name(binding) {
                        row.range = range;
                    }
                }
                _ => {
                    conflicts.insert(exported.clone());
                }
            }
        }
        conflicts.into_iter().collect()
    }

    /// Exports of an imported name that the module binds again, as in
    /// `let { f } = require('./x'); f = wrap(f); module.exports = { f }`.
    fn rebound_reexports(&self, rows: &[ExtractedImportName]) -> BTreeSet<String> {
        let source = |row: &ExtractedImportName| (row.module.clone(), row.imported.clone());
        let rebound: HashSet<_> = rows
            .iter()
            .filter(|row| {
                row.local
                    .as_deref()
                    .is_some_and(|local| self.module_bindings(local).len() > 1)
            })
            .map(source)
            .collect();
        rows.iter()
            .filter(|row| row.module.is_some() && rebound.contains(&source(row)))
            .filter_map(|row| row.exported.clone())
            .collect()
    }

    /// One more row for each module name that no row or only a replaced declaration stands for.
    /// Without it an attribute of a package would look like a submodule.
    fn python_conflicts(&self, rows: &[ExtractedImportName]) -> Vec<String> {
        let mut exported: HashMap<&str, usize> = HashMap::new();
        for name in rows.iter().filter_map(|row| row.exported.as_deref()) {
            *exported.entry(name).or_default() += 1;
        }
        let names: BTreeSet<&String> = self
            .bindings
            .names
            .keys()
            .chain(&self.bindings.rebound)
            .collect();
        let mut conflicts = Vec::new();
        for name in names {
            let bindings = self.module_bindings(name);
            let rebound = self.bindings.rebound.contains(name);
            let bound = !bindings.is_empty() || rebound;
            if !bound || name.contains('.') {
                continue;
            }
            let wanted = if bindings.len() > 1 || rebound { 2 } else { 1 };
            let known = exported.get(name.as_str()).copied().unwrap_or(0);
            for _ in known..wanted {
                conflicts.push(name.clone());
            }
        }
        conflicts
    }

    /// Bindings of the module scope, without the stubs that `@overload` replaces.
    fn module_bindings(&self, name: &str) -> Vec<&Binding> {
        let bindings = self.bindings.names.get(name).map_or(&[][..], Vec::as_slice);
        bindings
            .iter()
            .filter(|binding| binding.scope == self.bindings.root && !binding.in_class)
            .filter(|binding| binding.kind != BindingKind::DottedImportRoot)
            .filter(|binding| match binding.kind {
                BindingKind::Function(start) | BindingKind::UnprovenFunction(start) => {
                    !self.bindings.overload_stubs.contains(&start)
                }
                _ => true,
            })
            .collect()
    }

    fn declared_name(&self, binding: &Binding) -> Option<ByteRange> {
        let BindingKind::Function(start) = binding.kind else {
            return None;
        };
        let &(start, end) = self.bindings.function_names.get(&start)?;
        ByteRange::new(start as u64, end as u64).ok()
    }
}

fn unlinkable(name: String, range: ByteRange) -> ExtractedImportName {
    ExtractedImportName {
        local: None,
        exported: Some(name.clone()),
        imported: name,
        module: None,
        range,
    }
}
