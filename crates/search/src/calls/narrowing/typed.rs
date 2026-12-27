//! Receiver policies for C# and PHP that walk a named type's hierarchy.

use super::{
    Owners,
    hierarchy::Chain,
    hierarchy::Hierarchy,
    last_segment,
    policy::{HierarchyEvidence, Targets},
    written_class::{Declared, declared},
};
use crate::calls::folds_case;
use crate::calls::state::State;
use rhumbly_core::{Language, PathHead, ReceiverKind, ReceiverPath, split_arity};
use rhumbly_store::{CallDefinition, StoreError, StoredReference};

/// The type to start from and what the call may conclude when no definer is found.
pub(super) struct Typed<'name> {
    pub(super) language: Language,
    pub(super) name: &'name str,
    /// Generic arity written with the type, when known. It only filters repo types.
    pub(super) arity: Option<u8>,
    pub(super) receiver: ReceiverKind,
    /// The call can only reach members of this type and its bases. Without it a missing
    /// definer excludes nothing.
    pub(super) own_closed: bool,
}

pub(super) fn expression_policy<'a>(
    state: &mut State<'_, '_>,
    owners: &mut Owners,
    reference: &StoredReference,
    language: Language,
    enclosing: Option<&CallDefinition>,
    definitions: &[CallDefinition],
) -> Result<Targets<'a>, StoreError> {
    if let Some(path) = reference
        .receiver_path
        .as_deref()
        .and_then(ReceiverPath::parse)
    {
        if let PathHead::Scoped(name) = path.head
            && (language != Language::CSharp || !owners.scoped_head(state, enclosing, name)?)
        {
            return Ok(Targets::Name);
        }
        // The class a chain starts from, by its full name instead of the short one in the path.
        let head = match reference.receiver_class.as_deref() {
            Some(class) => Some(declared(state, &mut owners.hierarchy, language, class)?),
            None => None,
        };
        if path.head == PathHead::Unknown {
            return Ok(match head {
                None | Some(Declared::No) => Targets::UnknownReceiver,
                Some(Declared::Yes | Declared::Shared | Declared::Unknown) => Targets::Name,
            });
        }
        if head == Some(Declared::No) {
            return Ok(Targets::UnknownReceiver);
        }
        return path_policy(state, &mut owners.hierarchy, path, language, definitions);
    }
    let hierarchy = &mut owners.hierarchy;
    let Some((name, arity)) = reference.receiver_type.as_deref().map(split_arity) else {
        return Ok(Targets::Name);
    };
    if name.is_empty() {
        return Ok(Targets::Name);
    }
    let typed = Typed {
        language,
        name,
        arity,
        receiver: ReceiverKind::Expression,
        own_closed: false,
    };
    let chain = hierarchy.chain(state, language, name, arity, false)?;
    hierarchy_targets(
        state,
        hierarchy,
        &typed,
        chain,
        definitions,
        HierarchyEvidence::Receiver,
        // A malformed stored path permits positive type evidence but cannot exclude all matches.
        reference.receiver_path.is_none(),
    )
}

pub(super) fn unknown_receiver(reference: &StoredReference) -> bool {
    reference
        .receiver_path
        .as_deref()
        .and_then(ReceiverPath::parse)
        .is_some_and(|path| path.head == PathHead::Unknown && reference.receiver_class.is_none())
}

/// A PHP `instanceof` type narrows only when it defines the method. Otherwise the name
/// matches stay, because the value may be a subclass that declares the method.
fn instance_policy<'a>(
    state: &mut State<'_, '_>,
    hierarchy: &mut Hierarchy,
    path: ReceiverPath<'_>,
    language: Language,
    definitions: &[CallDefinition],
) -> Result<Targets<'a>, StoreError> {
    if language != Language::Php || !path.members.is_empty() {
        return Ok(Targets::Name);
    }
    let chain = hierarchy.chain(state, language, path.head.name(), path.head_arity, false)?;
    if !chain.uncertain
        && let Some(level) = chain.nearest(definitions)
    {
        return Ok(Targets::Hierarchy {
            chain,
            level,
            evidence: HierarchyEvidence::Receiver,
        });
    }
    Ok(Targets::Name)
}

fn path_policy<'a>(
    state: &mut State<'_, '_>,
    hierarchy: &mut Hierarchy,
    path: ReceiverPath<'_>,
    language: Language,
    definitions: &[CallDefinition],
) -> Result<Targets<'a>, StoreError> {
    match path.head {
        PathHead::Instance(_) => {
            return instance_policy(state, hierarchy, path, language, definitions);
        }
        PathHead::Unknown => return Ok(Targets::UnknownReceiver),
        PathHead::Type(_) | PathHead::Static(_) | PathHead::Scoped(_) => {}
    }
    let mut chain = hierarchy.chain(state, language, path.head.name(), path.head_arity, false)?;
    if !matches!(path.head, PathHead::Type(_)) && !chain.resolved {
        // What a static method of an outside PHP class returns is not known.
        let outside_call = language == Language::Php && !path.members.is_empty();
        return Ok(if outside_call && !chain.uncertain {
            Targets::UnknownReceiver
        } else {
            Targets::Name
        });
    }
    let mut value_type = None;
    for member in &path.members {
        value_type = hierarchy
            .members
            .value_type(state, language, &chain, *member)?;
        let Some((name, arity)) = value_type.as_deref().map(split_arity) else {
            return Ok(Targets::Name);
        };
        chain = hierarchy.chain(state, language, name, arity, false)?;
    }
    let (name, arity) = value_type
        .as_deref()
        .map_or((path.head.name(), path.head_arity), split_arity);
    let typed = Typed {
        language,
        name,
        arity,
        receiver: ReceiverKind::Expression,
        own_closed: false,
    };
    let evidence = if !path.members.is_empty() {
        HierarchyEvidence::Chain
    } else if matches!(path.head, PathHead::Scoped(_)) {
        HierarchyEvidence::Scoped
    } else {
        HierarchyEvidence::Receiver
    };
    hierarchy_targets(state, hierarchy, &typed, chain, definitions, evidence, true)
}

/// Links to the nearest definers in the chain. An untrustworthy chain, or one that may be
/// missing members, never narrows: the call keeps its name-match candidates.
pub(super) fn hierarchy_policy<'a>(
    state: &mut State<'_, '_>,
    hierarchy: &mut Hierarchy,
    typed: &Typed<'_>,
    definitions: &[CallDefinition],
) -> Result<Targets<'a>, StoreError> {
    let super_like = typed.receiver == ReceiverKind::SuperLike;
    let chain = hierarchy.chain(state, typed.language, typed.name, typed.arity, super_like)?;
    hierarchy_targets(
        state,
        hierarchy,
        typed,
        chain,
        definitions,
        HierarchyEvidence::Own,
        true,
    )
}

fn hierarchy_targets<'a>(
    state: &mut State<'_, '_>,
    hierarchy: &mut Hierarchy,
    typed: &Typed<'_>,
    chain: Chain,
    definitions: &[CallDefinition],
    evidence: HierarchyEvidence,
    allow_exclusion: bool,
) -> Result<Targets<'a>, StoreError> {
    if !chain.uncertain {
        if let Some(level) = hierarchy.nearest(typed, &chain, definitions) {
            return Ok(Targets::Hierarchy {
                chain,
                level,
                evidence,
            });
        }
        if allow_exclusion && can_exclude(&chain, typed) {
            return exclude(state, hierarchy, typed, chain, definitions, evidence);
        }
    }
    Ok(if typed.receiver == ReceiverKind::SuperLike {
        Targets::BaseFallback {
            name: typed.name.to_owned(),
            fold: folds_case(typed.language),
        }
    } else {
        Targets::Name
    })
}

/// The chain has no definer and is known to be complete enough to say so. Only C# extension
/// methods can still apply.
fn exclude<'a>(
    state: &mut State<'_, '_>,
    hierarchy: &mut Hierarchy,
    typed: &Typed<'_>,
    mut chain: Chain,
    definitions: &[CallDefinition],
    evidence: HierarchyEvidence,
) -> Result<Targets<'a>, StoreError> {
    if typed.language == Language::CSharp {
        hierarchy.admit_external_extensions(state, typed.language, &mut chain, definitions)?;
        if definitions
            .iter()
            .any(|definition| chain.matches_extension(definition))
        {
            return Ok(Targets::Extension { chain, evidence });
        }
    }
    Ok(Targets::Empty)
}

fn can_exclude(chain: &Chain, typed: &Typed<'_>) -> bool {
    if typed.receiver == ReceiverKind::Expression {
        return !chain.resolved || chain.complete;
    }
    chain.resolved && typed.own_closed && (typed.language != Language::Php || chain.closed)
}

/// Unqualified C# calls may reach a member of any enclosing type. Links to the nearest
/// definer of the first enclosing type that has one; otherwise keeps name matching.
pub(super) fn outward<'a>(
    state: &mut State<'_, '_>,
    hierarchy: &mut Hierarchy,
    enclosing_types: &[String],
    definitions: &[CallDefinition],
) -> Result<Targets<'a>, StoreError> {
    for outer in enclosing_types {
        let Some(name) = last_segment(outer) else {
            break;
        };
        // Enclosing types carry no written arity: every repo type of the name is kept.
        let chain = hierarchy.chain(state, Language::CSharp, name, None, false)?;
        if chain.uncertain {
            break;
        }
        if let Some(level) = chain.nearest(definitions) {
            return Ok(Targets::Hierarchy {
                chain,
                level,
                evidence: HierarchyEvidence::Own,
            });
        }
    }
    Ok(Targets::Name)
}
