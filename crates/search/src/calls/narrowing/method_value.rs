//! Methods passed as values. The stored row is only a name in argument position, so it counts
//! as a reference when type evidence leads to a method, and never through its name alone.

use super::{Owners, TargetCache, last_segment, narrow, policy::Targets};
use crate::calls::{folds_case, state::State};
use rhumbly_core::{Language, ReceiverKind, ReferenceKind, RelativePath, SymbolKind};
use rhumbly_store::{CallDefinition, StoreError, StoredReference, SymbolQuery};

/// Members that a value expression reaches instead of a method of the same name.
const VALUE_MEMBERS: &[SymbolKind] = &[
    SymbolKind::Property,
    SymbolKind::Field,
    SymbolKind::Constant,
    SymbolKind::Static,
    SymbolKind::Event,
    SymbolKind::Enum,
];

/// Keeps targets found through a type. An extension method is dropped, because a member the
/// index cannot see, such as an inherited property, would win over it.
pub(super) fn require_evidence<'a>(
    state: &mut State<'_, '_>,
    reference: &StoredReference,
    language: Language,
    targets: Targets<'a>,
) -> Result<Targets<'a>, StoreError> {
    let (chain, level) = match &targets {
        Targets::Hierarchy { chain, level, .. } => (chain, *level),
        Targets::Local { .. } => return Ok(targets),
        _ => return Ok(Targets::Empty),
    };
    let query = SymbolQuery {
        name: &reference.name,
        ignore_case: folds_case(language),
        kinds: VALUE_MEMBERS,
    };
    let cap = state.limits().count_cap;
    let found = state.snapshot.definitions(&query, Some(language), cap + 1);
    let Some(scan) = state.guard(found)? else {
        return Ok(Targets::Empty);
    };
    let hidden = scan.cap_hit
        || scan.definitions.iter().any(|member| {
            chain
                .level(member)
                .is_some_and(|member_level| member_level <= level)
        });
    Ok(if hidden { Targets::Empty } else { targets })
}

/// Targets on the type written before the name, or on the enclosing type of a bare name.
pub(super) fn written_owner(
    reference: &StoredReference,
    enclosing: Option<&CallDefinition>,
) -> Targets<'static> {
    let owner = match reference.receiver {
        ReceiverKind::None | ReceiverKind::SelfLike => enclosing
            .and_then(|definition| definition.symbol.container.as_deref())
            .and_then(last_segment),
        ReceiverKind::Expression => reference.written_type(),
        ReceiverKind::SuperLike | ReceiverKind::Path => None,
    };
    owner.map_or(Targets::Empty, |name| {
        Targets::WrittenOwner(name.to_owned())
    })
}

/// Whether a stored reference is worth reporting: every call is, and a method value is when it
/// reaches a method. None when a lookup cap ended the query.
pub(in crate::calls) fn reaches_method(
    state: &mut State<'_, '_>,
    owners: &mut Owners,
    cache: &mut TargetCache,
    reference: &StoredReference,
    call_path: &RelativePath,
    language: Language,
    enclosing: Option<&CallDefinition>,
) -> Result<Option<bool>, StoreError> {
    if reference.kind != ReferenceKind::MethodValue {
        return Ok(Some(true));
    }
    let Some(scan) = cache.rows(state, &reference.name, language)? else {
        return Ok(None);
    };
    let selection = narrow(
        state,
        owners,
        reference,
        call_path,
        language,
        enclosing,
        Some(&scan),
    )?;
    Ok(Some(selection.reaches_any(&scan)))
}
