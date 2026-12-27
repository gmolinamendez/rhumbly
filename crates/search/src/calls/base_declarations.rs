//! Declarations of a queried method on the base types of its class.
//!
//! A call on an interface or base class can run the queried method, and `callers` links it to the
//! base declaration only. Which class runs is not known, so the report points to those
//! declarations and links nothing.

use super::{BaseDeclarations, Root, folds_case, narrowing::Owners, state::State};
use rhumbly_core::{Language, SymbolKind};
use rhumbly_store::{CallDefinition, StoreError, SymbolQuery};

/// A bare name with more definitions than this already matches the base declarations.
const MAX_ROOTS: usize = 32;
const MAX_NAMES: usize = 3;
/// Base types looked at for one query.
const MAX_TYPES: usize = 64;
/// Bytes that a listed name costs beside its own text.
const NAME_COST: usize = 24;

/// Finds the nearest declarations that the query does not match itself. Base types are matched
/// by name. The lookup is only a hint: it leaves no trace in the state of the results.
pub(super) fn find(
    state: &mut State<'_, '_>,
    roots: &[Root],
) -> Result<BaseDeclarations, StoreError> {
    let mut found = BaseDeclarations::default();
    if roots.len() > MAX_ROOTS || state.stopped() {
        return Ok(found);
    }
    let reasons = state.reasons.clone();
    let omitted_paths = state.omitted_paths;
    let skipped = state.ground.files.skipped.clone();
    let searched = search(state, roots, &mut found);
    state.reasons = reasons;
    state.omitted_paths = omitted_paths;
    state.ground.files.skipped = skipped;
    state.timed_out = false;
    searched?;
    let format = state.request.format;
    let mut fits = true;
    found.names.retain(|name| {
        fits = fits && state.pack.detail(format.text_len(name) + NAME_COST);
        fits
    });
    found.more |= !fits;
    Ok(found)
}

fn search(
    state: &mut State<'_, '_>,
    roots: &[Root],
    found: &mut BaseDeclarations,
) -> Result<(), StoreError> {
    let mut owners = Owners::default();
    let mut types_left = MAX_TYPES;
    for (method, hit) in roots {
        let language = hit.language;
        if matches!(language, Language::Rust | Language::Go)
            || hit.kind != SymbolKind::Method
            || method.extension_receiver.is_some()
        {
            continue;
        }
        let owner = state.snapshot.implementation_owner(method);
        let Some(Some(owner)) = state.guard(owner)? else {
            continue;
        };
        for base in owners.base_names(state, language, &owner)? {
            let query = SymbolQuery {
                name: &base,
                ignore_case: folds_case(language),
                kinds: SymbolKind::BASE_TYPES,
            };
            let types = state
                .snapshot
                .definitions(&query, Some(language), types_left + 1);
            let Some(types) = state.guard(types)? else {
                return Ok(());
            };
            for declaring in types.definitions {
                if types_left == 0 || state.stopped() {
                    found.more = true;
                    return Ok(());
                }
                types_left -= 1;
                add_methods(state, roots, method, &declaring, found)?;
                if found.more {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

fn add_methods(
    state: &mut State<'_, '_>,
    roots: &[Root],
    method: &CallDefinition,
    declaring: &CallDefinition,
    found: &mut BaseDeclarations,
) -> Result<(), StoreError> {
    let members =
        state
            .snapshot
            .implementation_members(declaring, &method.symbol.name, MAX_NAMES + 1);
    let Some(members) = state.guard(members)? else {
        return Ok(());
    };
    for row in &members.definitions {
        if queried(roots, row) {
            continue;
        }
        let Some(base) = state.ground.definition(row) else {
            continue;
        };
        if found.names.contains(&base.qualified_name) {
            continue;
        }
        if found.names.len() == MAX_NAMES {
            found.more = true;
            return Ok(());
        }
        found.names.push(base.qualified_name);
    }
    Ok(())
}

fn queried(roots: &[Root], row: &CallDefinition) -> bool {
    roots
        .iter()
        .any(|(root, _)| (root.extraction_id, root.ordinal) == (row.extraction_id, row.ordinal))
}
