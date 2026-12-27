//! Arity can remove targets selected by receiver evidence.

use super::{Owners, Targets, hierarchy::Chain, last_segment};
use crate::calls::state::State;
use rhumbly_core::{Language, PathHead, ReceiverKind, ReceiverPath, SymbolKind};
use rhumbly_store::{CallDefinition, StoreError, StoredReference};

#[derive(Default)]
pub(super) enum Filter {
    #[default]
    Disabled,
    CSharp {
        count: u16,
        static_or_unqualified: bool,
    },
    Php(u8),
    Go(u8),
}

impl Filter {
    pub(super) fn allows(&self, definition: &CallDefinition) -> bool {
        let Some(min) = definition.param_min else {
            return true;
        };
        match *self {
            Self::Disabled => true,
            Self::Php(count) => count >= min,
            Self::Go(count) => count >= min && definition.param_max.is_none_or(|max| count <= max),
            Self::CSharp {
                count,
                static_or_unqualified,
            } => {
                let fits = |n| {
                    n >= u16::from(min)
                        && definition.param_max.is_none_or(|max| n <= u16::from(max))
                };
                if definition.extension_receiver.is_none() {
                    fits(count)
                } else {
                    fits(count + 1) || static_or_unqualified && fits(count)
                }
            }
        }
    }
}

pub(super) fn select(
    state: &mut State<'_, '_>,
    owners: &mut Owners,
    reference: &StoredReference,
    language: Language,
    targets: &Targets<'_>,
    definitions: &[CallDefinition],
) -> Result<Filter, StoreError> {
    let Some(count) = reference.argument_count else {
        return Ok(Filter::Disabled);
    };
    match language {
        Language::Rust | Language::TypeScript | Language::JavaScript | Language::Python => {
            Ok(Filter::Disabled)
        }
        Language::Go
            if reference.receiver == ReceiverKind::None
                || (reference.receiver_type.is_some() && reference.import_ordinal.is_none())
                || !matches!(targets, Targets::Name) =>
        {
            Ok(Filter::Go(count))
        }
        Language::Go => Ok(Filter::Disabled),
        Language::CSharp => Ok(Filter::CSharp {
            count: count.into(),
            static_or_unqualified: accepts_static_form(reference),
        }),
        Language::Php => {
            let check = definitions.iter().any(|row| {
                row.symbol.kind == SymbolKind::Method
                    && row.param_min.is_some_and(|min| count < min)
                    && targets.allows(row)
            });
            if check
                && reference.receiver != ReceiverKind::None
                && !php_methods(state, owners, reference, targets)?
            {
                return Ok(Filter::Disabled);
            }
            Ok(Filter::Php(count))
        }
    }
}

fn accepts_static_form(reference: &StoredReference) -> bool {
    match reference.receiver {
        ReceiverKind::None | ReceiverKind::Path => true,
        ReceiverKind::SelfLike | ReceiverKind::SuperLike => false,
        ReceiverKind::Expression => {
            match reference
                .receiver_path
                .as_deref()
                .and_then(ReceiverPath::parse)
            {
                Some(path) => {
                    path.members.is_empty()
                        && matches!(path.head, PathHead::Static(_) | PathHead::Scoped(_))
                }
                // An unbound spelling can denote a static type or an instance.
                None => reference.receiver_type.is_none(),
            }
        }
    }
}

fn php_methods(
    state: &mut State<'_, '_>,
    owners: &mut Owners,
    reference: &StoredReference,
    targets: &Targets<'_>,
) -> Result<bool, StoreError> {
    if let Targets::Hierarchy { chain, .. } = targets {
        return magic_free(state, owners, chain);
    }
    // Plain PHP static calls already carry the receiver in their path qualifier.
    if reference.receiver == ReceiverKind::Path
        && let Some(name) = reference.qualifier.as_deref().and_then(last_segment)
    {
        let chain = owners
            .hierarchy
            .chain(state, Language::Php, name, None, false)?;
        return magic_free(state, owners, &chain);
    }
    Ok(false)
}

fn magic_free(
    state: &mut State<'_, '_>,
    owners: &mut Owners,
    chain: &Chain,
) -> Result<bool, StoreError> {
    if !chain.complete {
        return Ok(false);
    }
    owners.hierarchy.members.no_php_magic(state, chain)
}
