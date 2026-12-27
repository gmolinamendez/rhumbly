//! Calls without a receiver that extraction tied to their own file or Go package.

use super::{Owners, policy::Targets};
use crate::calls::state::State;
use rhumbly_core::{Language, PlainScope, RelativePath, SymbolKind};
use rhumbly_store::{DefinitionScan, StoreError, StoredReference, SymbolQuery};
use std::{collections::BTreeMap, rc::Rc};

const CACHE_CAP: usize = 1024;

/// Go declarations that take a package-level name without being callable definitions.
const OTHER_DECLARATIONS: &[SymbolKind] = &[
    SymbolKind::Static,
    SymbolKind::Constant,
    SymbolKind::TypeAlias,
    SymbolKind::Interface,
];

/// All Go package-level declarations (functions, types, constants, variables).
const ALL_PACKAGE_DECLARATIONS: &[SymbolKind] = &[
    SymbolKind::Function,
    SymbolKind::Struct,
    SymbolKind::Interface,
    SymbolKind::TypeAlias,
    SymbolKind::Constant,
    SymbolKind::Static,
];

/// Files that declare a Go name at package level. None when the lookup was cut.
#[derive(Default)]
pub(super) struct PackageNames {
    other: BTreeMap<String, Option<Rc<Vec<RelativePath>>>>,
    all: BTreeMap<String, Option<Rc<Vec<RelativePath>>>>,
}

/// Links to the one function that the scope reaches. Any doubt keeps the name matches.
pub(super) fn policy<'a>(
    state: &mut State<'_, '_>,
    owners: &mut Owners,
    reference: &StoredReference,
    call_path: &'a RelativePath,
    language: Language,
    scan: Option<&DefinitionScan>,
) -> Result<Targets<'a>, StoreError> {
    let Some((scope, scan)) = reference.plain_scope.zip(scan.filter(|scan| whole(scan))) else {
        return Ok(Targets::Name);
    };
    let targets = Targets::Plain {
        scope,
        path: call_path,
    };
    let mut reached = scan
        .definitions
        .iter()
        .filter(|definition| targets.allows(definition));
    if reached.next().is_none() || reached.next().is_some() {
        return Ok(Targets::Name);
    }
    if scope == PlainScope::Package {
        // Files under different build constraints can declare one name in different ways.
        let struct_declared = scan.definitions.iter().any(|definition| {
            definition.symbol.kind == SymbolKind::Struct
                && scope.reaches(call_path, &definition.symbol.path)
        });
        let others = owners
            .package_names
            .files(state, &reference.name, language)?;
        let only_function = others.is_some_and(|files| {
            !files
                .iter()
                .any(|declaration| scope.reaches(call_path, declaration))
        });
        if struct_declared || !only_function {
            return Ok(Targets::Name);
        }
    }
    Ok(targets)
}

fn whole(scan: &DefinitionScan) -> bool {
    !scan.cap_hit && scan.omitted_paths == 0 && scan.invalid == 0
}

impl PackageNames {
    pub(super) fn files(
        &mut self,
        state: &mut State<'_, '_>,
        name: &str,
        language: Language,
    ) -> Result<Option<Rc<Vec<RelativePath>>>, StoreError> {
        query_package_files(&mut self.other, state, name, language, OTHER_DECLARATIONS)
    }

    /// Files declaring any containerless Go symbol of `name`, or `None` if cut.
    pub(super) fn all_files(
        &mut self,
        state: &mut State<'_, '_>,
        name: &str,
        language: Language,
    ) -> Result<Option<Rc<Vec<RelativePath>>>, StoreError> {
        query_package_files(
            &mut self.all,
            state,
            name,
            language,
            ALL_PACKAGE_DECLARATIONS,
        )
    }
}

fn query_package_files(
    cache: &mut BTreeMap<String, Option<Rc<Vec<RelativePath>>>>,
    state: &mut State<'_, '_>,
    name: &str,
    language: Language,
    kinds: &'static [SymbolKind],
) -> Result<Option<Rc<Vec<RelativePath>>>, StoreError> {
    if let Some(files) = cache.get(name) {
        return Ok(files.clone());
    }
    let query = SymbolQuery {
        name,
        ignore_case: false,
        kinds,
    };
    let cap = state.limits().count_cap;
    let found = state.snapshot.definitions(&query, Some(language), cap + 1);
    let Some(scan) = state.guard(found)? else {
        return Ok(None);
    };
    state.note_lookup(scan.cap_hit, "target_cap", scan.omitted_paths, scan.invalid);
    let complete = whole(&scan);
    let files: Vec<_> = scan
        .definitions
        .into_iter()
        .filter(|definition| definition.symbol.container.is_none())
        .map(|definition| definition.symbol.path)
        .collect();
    let bytes = files.iter().map(|path| path.as_str().len()).sum::<usize>();
    if !state.charge_lookup(name.len() + bytes) {
        return Ok(None);
    }
    let files = complete.then(|| Rc::new(files));
    if cache.len() < CACHE_CAP {
        cache.insert(name.to_owned(), files.clone());
    }
    Ok(files)
}
