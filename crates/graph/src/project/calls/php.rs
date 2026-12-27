//! PHP receivers that are resolved by full class name, or that give no evidence of a class.

use super::super::{
    hierarchy::BaseLinks,
    nodes::{LookupIndex, SymbolEntry, normalize_key},
};
use super::matches_receiver_type;
use rhumbly_core::{Certainty, GLOBAL_MARKER, Language, PathHead, ReceiverKind, ReceiverPath};
use rhumbly_store::StoredReference;

/// Targets of a call on a written class or on a receiver of unknown class. None leaves the call
/// to the rules that every language shares.
pub(super) fn targets<'a>(
    reference: &StoredReference,
    candidates: &[usize],
    symbols: &'a [SymbolEntry],
    lookup: &LookupIndex,
    bases: &BaseLinks,
) -> Option<(Vec<&'a SymbolEntry>, Certainty)> {
    if receiver_unknown(reference, lookup) {
        return Some((Vec::new(), Certainty::Unresolved));
    }
    let class = reference
        .receiver_class
        .as_deref()
        .filter(|_| reference.receiver == ReceiverKind::Path)?
        .replace(GLOBAL_MARKER, ".");
    let methods_of = |container: &str| {
        let container = normalize_key(Language::Php, container);
        candidates
            .iter()
            .map(|&index| &symbols[index])
            .filter(|symbol| {
                symbol
                    .container
                    .as_deref()
                    .is_some_and(|owner| normalize_key(Language::Php, owner) == container)
            })
            .collect::<Vec<_>>()
    };
    let declared = methods_of(&class);
    if !declared.is_empty() {
        return Some((declared, Certainty::Inferred));
    }
    let types = lookup.declared(Language::Php, &class);
    if !types.is_empty() {
        return Some((bases.inherited(types, methods_of), Certainty::Candidate));
    }
    // The index does not declare the class, for example because of a run-time class alias.
    let short_name = class.rsplit('.').next().unwrap_or(&class);
    let named = candidates
        .iter()
        .map(|&index| &symbols[index])
        .filter(|symbol| matches_receiver_type(Language::Php, symbol, short_name))
        .collect();
    Some((named, Certainty::Candidate))
}

/// A class chosen at run time, or a value returned by a static method of an outside class.
fn receiver_unknown(reference: &StoredReference, lookup: &LookupIndex) -> bool {
    let Some(path) = reference
        .receiver_path
        .as_deref()
        .and_then(ReceiverPath::parse)
    else {
        return false;
    };
    let head = reference.receiver_class.as_deref().map(|class| {
        let class = class.replace(GLOBAL_MARKER, ".");
        !lookup.declared(Language::Php, &class).is_empty()
    });
    match path.head {
        PathHead::Unknown => head != Some(true),
        PathHead::Static(name) if !path.members.is_empty() => {
            !head.unwrap_or_else(|| !lookup.match_base(Language::Php, name).is_empty())
        }
        _ => false,
    }
}
