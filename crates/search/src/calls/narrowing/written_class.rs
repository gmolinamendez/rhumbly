//! PHP classes whose full name the file gives, before `::` or at the start of a chain.

use super::{
    hierarchy::Hierarchy,
    last_segment,
    policy::{HierarchyEvidence, Targets},
    same,
};
use crate::calls::{folds_case, state::State};
use rhumbly_core::{GLOBAL_MARKER, Language, SymbolKind};
use rhumbly_store::{CallDefinition, StoreError, StoredReference, SymbolQuery};

/// Whether the index declares a class under its full name.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Declared {
    Yes,
    /// Other classes have the same short name, so its bases cannot be told from theirs.
    Shared,
    No,
    /// A cap or an unreadable row hides the answer.
    Unknown,
}

/// Links to the method the written class declares. An inherited method stays a candidate,
/// because bases are stored by short name. A class the index does not declare, such as a class
/// alias made at run time, keeps the name matches in a container of that short name.
pub(super) fn policy<'a>(
    state: &mut State<'_, '_>,
    hierarchy: &mut Hierarchy,
    reference: &StoredReference,
    language: Language,
    definitions: &[CallDefinition],
) -> Result<Targets<'a>, StoreError> {
    let Some(name) = reference.receiver_class.as_deref() else {
        return Ok(Targets::Name);
    };
    let class = name.replace(GLOBAL_MARKER, ".");
    let fold = folds_case(language);
    if definitions
        .iter()
        .any(|definition| same(definition.symbol.container.as_deref(), Some(&class), fold))
    {
        return Ok(Targets::WrittenClass(class));
    }
    let short_name = last_segment(&class).unwrap_or(&class).to_owned();
    match declared(state, hierarchy, language, name)? {
        Declared::Yes => {}
        Declared::Shared => return Ok(Targets::UnknownReceiver),
        Declared::No | Declared::Unknown => return Ok(Targets::NamedContainer(short_name)),
    }
    let chain = hierarchy.chain(state, language, &short_name, None, true)?;
    if chain.uncertain {
        return Ok(Targets::NamedContainer(short_name));
    }
    Ok(match chain.nearest(definitions) {
        Some(level) => Targets::Hierarchy {
            chain,
            level,
            evidence: HierarchyEvidence::ShortBaseName,
        },
        None => Targets::Empty,
    })
}

/// `name` separates its segments with `\`.
pub(super) fn declared(
    state: &mut State<'_, '_>,
    hierarchy: &mut Hierarchy,
    language: Language,
    name: &str,
) -> Result<Declared, StoreError> {
    if let Some(known) = hierarchy.classes.get(name) {
        return Ok(*known);
    }
    let class = name.replace(GLOBAL_MARKER, ".");
    let fold = folds_case(language);
    let query = SymbolQuery {
        name: last_segment(&class).unwrap_or(&class),
        ignore_case: fold,
        kinds: SymbolKind::BASE_TYPES,
    };
    let cap = state.limits().count_cap;
    let found = state.snapshot.definitions(&query, Some(language), cap + 1);
    let Some(scan) = state.guard(found)? else {
        return Ok(Declared::Unknown);
    };
    let is_class = |row: &CallDefinition| {
        let symbol = &row.symbol;
        let declared = match &symbol.container {
            Some(container) => format!("{container}.{}", symbol.name),
            None => symbol.name.clone(),
        };
        same(Some(&declared), Some(&class), fold)
    };
    let matches = scan.definitions.iter().filter(|row| is_class(row)).count();
    let answer = if matches > 0 && matches < scan.definitions.len() {
        Declared::Shared
    } else if matches > 0 && !scan.cap_hit {
        Declared::Yes
    } else if scan.cap_hit || scan.omitted_paths > 0 || scan.invalid > 0 {
        Declared::Unknown
    } else {
        Declared::No
    };
    if state.charge_lookup(size_of::<(String, Declared)>() + name.len()) {
        hierarchy.classes.insert(name.to_owned(), answer);
    }
    Ok(answer)
}
