//! Calls without a receiver that extraction tied to their own file or Go package.

use super::super::nodes::{LookupIndex, SymbolEntry};
use rhumbly_core::{PlainScope, ReceiverKind, ReferenceKind, RelativePath, SymbolKind};
use rhumbly_store::StoredReference;

/// The only function that the call's scope reaches, by the rule that search applies too.
pub(super) fn target<'a>(
    reference: &StoredReference,
    call_path: &RelativePath,
    candidates: &[usize],
    symbols: &'a [SymbolEntry],
    lookup: &LookupIndex,
) -> Option<&'a SymbolEntry> {
    if reference.kind != ReferenceKind::Call || reference.receiver != ReceiverKind::None {
        return None;
    }
    let scope = reference.plain_scope?;
    let mut reached = candidates
        .iter()
        .map(|&index| &symbols[index])
        .filter(|symbol| {
            symbol.kind == SymbolKind::Function
                && (scope == PlainScope::File || symbol.container.is_none())
                && scope.reaches(call_path, &symbol.path)
        });
    let target = reached.next()?;
    let shared = scope == PlainScope::Package
        && lookup
            .go_declarations
            .get(&reference.name)
            .into_iter()
            .flatten()
            .any(|&index| scope.reaches(call_path, &symbols[index].path));
    (reached.next().is_none() && !shared).then_some(target)
}
