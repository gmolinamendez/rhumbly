use super::{SymbolEntry, matches_receiver_type};
use rhumbly_core::{Certainty, Language, ReceiverKind};
use rhumbly_store::StoredReference;

/// Methods on the type written before a method value, or on the enclosing type of a bare name.
/// The name alone links nothing.
pub(super) fn method_value_targets<'a>(
    reference: &StoredReference,
    enclosing: Option<&'a SymbolEntry>,
    candidates: &[usize],
    symbols: &'a [SymbolEntry],
    language: Language,
) -> (Vec<&'a SymbolEntry>, Certainty) {
    let owner = match reference.receiver {
        ReceiverKind::Expression => reference.written_type(),
        ReceiverKind::None | ReceiverKind::SelfLike => enclosing
            .and_then(|symbol| symbol.container.as_deref())
            .and_then(|container| container.rsplit('.').next()),
        ReceiverKind::SuperLike | ReceiverKind::Path => None,
    };
    let targets: Vec<_> = owner.map_or_else(Vec::new, |owner| {
        candidates
            .iter()
            .map(|&index| &symbols[index])
            .filter(|symbol| matches_receiver_type(language, symbol, owner))
            .collect()
    });
    // The type is matched by its written name, without its hierarchy or its other members.
    (targets, Certainty::Candidate)
}
