//! Policies for calls through `this`, `self`, `base`, `parent` and unqualified C# calls.

use super::{
    Owners, last_segment,
    owners::MAX_ENCLOSING_TYPES,
    policy::Targets,
    typed::{Typed, hierarchy_policy, outward},
};
use crate::calls::{folds_case, state::State};
use rhumbly_core::{Language, ReceiverKind};
use rhumbly_store::{CallDefinition, StoreError, StoredReference};

pub(super) fn policy<'a>(
    state: &mut State<'_, '_>,
    owners: &mut Owners,
    reference: &StoredReference,
    language: Language,
    enclosing: Option<&CallDefinition>,
    definitions: &[CallDefinition],
) -> Result<Targets<'a>, StoreError> {
    let receiver = reference.receiver;
    if receiver == ReceiverKind::None
        && enclosing.is_some_and(|definition| state.ground.object_creation(definition, reference))
    {
        return Ok(Targets::Name);
    }
    let (owner, member) = owners.names(state, language, enclosing)?;
    if receiver != ReceiverKind::SuperLike {
        let local = Targets::Local {
            member,
            fold: folds_case(language),
        };
        if definitions
            .iter()
            .any(|definition| local.allows(definition))
        {
            return Ok(local);
        }
    }
    let Some(name) = owner.as_deref().and_then(last_segment) else {
        return Ok(Targets::Name);
    };
    let typed = Typed {
        language,
        name,
        arity: None,
        receiver,
        own_closed: true,
    };
    match (enclosing, language, receiver) {
        (Some(definition), Language::CSharp, ReceiverKind::None) => {
            unqualified_csharp(state, owners, typed, definition, definitions)
        }
        _ => hierarchy_policy(state, &mut owners.hierarchy, &typed, definitions),
    }
}

/// An unqualified C# call may also reach enclosing types and `using static` members, so the
/// own type alone can exclude definitions only for a top-level type in a file without either.
fn unqualified_csharp<'a>(
    state: &mut State<'_, '_>,
    owners: &mut Owners,
    mut typed: Typed<'_>,
    definition: &CallDefinition,
    definitions: &[CallDefinition],
) -> Result<Targets<'a>, StoreError> {
    typed.own_closed = false;
    let open = hierarchy_policy(state, &mut owners.hierarchy, &typed, definitions)?;
    if !matches!(open, Targets::Name) {
        return Ok(open);
    }
    let Some(types) = owners.enclosing_types(state, definition)? else {
        return Ok(open);
    };
    if types.len() > 1 || owners.imports_static_members(state, definition) {
        let outer = types
            .get(1..types.len().min(MAX_ENCLOSING_TYPES as usize))
            .unwrap_or(&[]);
        return outward(state, &mut owners.hierarchy, outer, definitions);
    }
    typed.own_closed = true;
    hierarchy_policy(state, &mut owners.hierarchy, &typed, definitions)
}
