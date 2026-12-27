use super::{
    ImportLookup, MAX_IMPORT_FILES, MAX_IMPORT_HOPS, MAX_IMPORT_ROWS, MAX_IMPORT_STEPS,
    ResolvedImport,
    module::{
        is_python_init, parent_dir, resolve_module, resolve_python_child,
        resolve_python_namespace_child,
    },
    valid_text,
};
use crate::StoredImportName;
use rhumbly_core::{Language, ReceiverKind, RelativePath};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Target {
    Local(ResolvedImport, String),
    Namespace { path: RelativePath, hops: usize },
}

enum Outcome {
    Found(Target),
    NotFound,
    Aborted,
}

struct Walker<'a, L> {
    lookup: &'a mut L,
    language: Language,
    visited: BTreeSet<RelativePath>,
    ancestors: Vec<RelativePath>,
    steps: usize,
    rows: usize,
}

pub(super) fn resolve<L: ImportLookup>(
    lookup: &mut L,
    language: Language,
    call_path: &RelativePath,
    receiver: ReceiverKind,
    called_name: &str,
    specifier: &str,
    imported: &str,
) -> Result<Option<ResolvedImport>, L::Error> {
    let mut walker = Walker {
        lookup,
        language,
        visited: BTreeSet::from([call_path.clone()]),
        ancestors: vec![call_path.clone()],
        steps: 0,
        rows: 0,
    };
    let initial = if imported == "*" {
        if receiver != ReceiverKind::Expression {
            return Ok(None);
        }
        let Some(module_file) = resolve_module(language, call_path, specifier, walker.lookup)?
        else {
            return Ok(None);
        };
        walker.lookup_export(&module_file, called_name, 1)?
    } else {
        let first = walker.follow_named(call_path, specifier, imported, 1)?;
        match (receiver, first) {
            (ReceiverKind::None, outcome) => outcome,
            (ReceiverKind::Expression, Outcome::Found(Target::Namespace { path, hops })) => {
                walker.lookup_export(&path, called_name, hops)?
            }
            _ => return Ok(None),
        }
    };
    match initial {
        Outcome::Found(Target::Local(resolved, name)) if name == called_name => Ok(Some(resolved)),
        _ => Ok(None),
    }
}

impl<L: ImportLookup> Walker<'_, L> {
    fn follow_named(
        &mut self,
        from_path: &RelativePath,
        specifier: &str,
        name: &str,
        hops: usize,
    ) -> Result<Outcome, L::Error> {
        if hops > MAX_IMPORT_HOPS {
            return Ok(Outcome::Aborted);
        }
        let resolved = resolve_module(self.language, from_path, specifier, self.lookup)?;
        match resolved {
            Some(target)
                if self.language == Language::Python
                    && target == *from_path
                    && is_python_init(from_path) =>
            {
                let child = resolve_python_child(parent_dir(from_path.as_str()), name, &mut |p| {
                    self.lookup.file_exists(p)
                })?;
                Ok(child.map_or(Outcome::NotFound, |path| {
                    Outcome::Found(Target::Namespace { path, hops })
                }))
            }
            Some(target) => self.lookup_export(&target, name, hops),
            None if self.language == Language::Python => {
                let child = resolve_python_namespace_child(from_path, specifier, name, &mut |p| {
                    self.lookup.file_exists(p)
                })?;
                Ok(child.map_or(Outcome::NotFound, |path| {
                    Outcome::Found(Target::Namespace { path, hops })
                }))
            }
            None => Ok(Outcome::NotFound),
        }
    }

    fn lookup_export(
        &mut self,
        file: &RelativePath,
        name: &str,
        hops: usize,
    ) -> Result<Outcome, L::Error> {
        if hops > MAX_IMPORT_HOPS || self.steps >= MAX_IMPORT_STEPS || self.ancestors.contains(file)
        {
            return Ok(Outcome::Aborted);
        }
        if !self.visited.contains(file) && self.visited.len() >= MAX_IMPORT_FILES {
            return Ok(Outcome::Aborted);
        }
        self.steps += 1;
        self.visited.insert(file.clone());
        let Some(imports) = self.lookup.import_names(file)? else {
            return Ok(Outcome::Aborted);
        };
        if !imports.complete {
            return Ok(Outcome::Aborted);
        }
        self.rows += imports.rows.len();
        if self.rows > MAX_IMPORT_ROWS {
            return Ok(Outcome::Aborted);
        }
        self.ancestors.push(file.clone());
        let outcome = self.resolve_in_file(file, &imports.rows, name, hops);
        self.ancestors.pop();
        outcome
    }

    fn resolve_in_file(
        &mut self,
        file: &RelativePath,
        rows: &[StoredImportName],
        name: &str,
        hops: usize,
    ) -> Result<Outcome, L::Error> {
        let mut matched: Option<&StoredImportName> = None;
        for row in rows {
            if !valid_row(row) {
                return Ok(Outcome::Aborted);
            }
            if row.exported.as_deref() == Some(name) {
                if matched.is_some() {
                    return Ok(Outcome::Aborted);
                }
                matched = Some(row);
            }
        }
        if let Some(row) = matched {
            return self.follow_row(file, row, hops);
        }
        if self.language == Language::Python {
            return self.python_submodule_fallback(file, name, hops);
        }
        if name == "default" {
            return Ok(Outcome::NotFound);
        }
        self.follow_stars(file, rows, name, hops)
    }

    fn follow_row(
        &mut self,
        file: &RelativePath,
        row: &StoredImportName,
        hops: usize,
    ) -> Result<Outcome, L::Error> {
        let Some(specifier) = row.module.as_deref() else {
            return Ok(Outcome::Found(Target::Local(
                ResolvedImport {
                    path: file.clone(),
                    export_range: row.range,
                },
                row.imported.clone(),
            )));
        };
        let next_hops = hops + 1;
        if next_hops > MAX_IMPORT_HOPS {
            return Ok(Outcome::Aborted);
        }
        if row.imported == "*" {
            let resolved = resolve_module(self.language, file, specifier, self.lookup)?;
            return Ok(resolved.map_or(Outcome::NotFound, |path| {
                Outcome::Found(Target::Namespace {
                    path,
                    hops: next_hops,
                })
            }));
        }
        self.follow_named(file, specifier, &row.imported, next_hops)
    }

    fn python_submodule_fallback(
        &mut self,
        file: &RelativePath,
        name: &str,
        hops: usize,
    ) -> Result<Outcome, L::Error> {
        if !is_python_init(file) {
            return Ok(Outcome::NotFound);
        }
        let next_hops = hops + 1;
        if next_hops > MAX_IMPORT_HOPS {
            return Ok(Outcome::Aborted);
        }
        let child = resolve_python_child(parent_dir(file.as_str()), name, &mut |p| {
            self.lookup.file_exists(p)
        })?;
        Ok(child.map_or(Outcome::NotFound, |path| {
            Outcome::Found(Target::Namespace {
                path,
                hops: next_hops,
            })
        }))
    }

    fn follow_stars(
        &mut self,
        file: &RelativePath,
        rows: &[StoredImportName],
        name: &str,
        hops: usize,
    ) -> Result<Outcome, L::Error> {
        let mut combined: Option<Target> = None;
        let mut followed = BTreeSet::new();
        for row in rows.iter().filter(|r| r.exported.as_deref() == Some("*")) {
            let Some(specifier) = row.module.as_deref() else {
                return Ok(Outcome::Aborted);
            };
            if !followed.insert(specifier) {
                continue;
            }
            let next_hops = hops + 1;
            if next_hops > MAX_IMPORT_HOPS {
                return Ok(Outcome::Aborted);
            }
            let Some(target_file) = resolve_module(self.language, file, specifier, self.lookup)?
            else {
                return Ok(Outcome::Aborted);
            };
            match self.lookup_export(&target_file, name, next_hops)? {
                Outcome::Aborted => return Ok(Outcome::Aborted),
                Outcome::NotFound => {}
                Outcome::Found(found) => match &mut combined {
                    None => combined = Some(found),
                    Some(existing) => {
                        if !merge_target(existing, &found) {
                            return Ok(Outcome::Aborted);
                        }
                    }
                },
            }
        }
        Ok(combined.map_or(Outcome::NotFound, Outcome::Found))
    }
}

fn merge_target(existing: &mut Target, found: &Target) -> bool {
    match (existing, found) {
        (Target::Local(r1, n1), Target::Local(r2, n2)) => r1 == r2 && n1 == n2,
        (Target::Namespace { path: p1, hops: h1 }, Target::Namespace { path: p2, hops: h2 })
            if p1 == p2 =>
        {
            *h1 = (*h1).max(*h2);
            true
        }
        _ => false,
    }
}

fn valid_row(row: &StoredImportName) -> bool {
    let imported_ok = valid_text(&row.imported);
    let local_ok = row
        .local
        .as_deref()
        .is_none_or(|v| valid_text(v) && v != "*");
    let exported_ok = row.exported.as_deref().is_none_or(valid_text);
    let module_ok = row.module.as_deref().is_none_or(valid_text);
    let has_target = row.local.is_some() || row.exported.is_some();
    let star_ok = row.exported.as_deref() != Some("*")
        || (row.imported == "*" && row.local.is_none() && row.module.is_some());
    let local_export_ok = row.module.is_some() || (row.local.is_none() && row.imported != "*");
    imported_ok && local_ok && exported_ok && module_ok && has_target && star_ok && local_export_ok
}
