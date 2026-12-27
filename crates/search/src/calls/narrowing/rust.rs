//! Rust receiver policies. Rust records no type hierarchy, so a policy that matches no
//! definition keeps the name-match candidates.

use super::{Owners, policy::Targets};
use crate::calls::state::State;
use rhumbly_core::{Language, ReceiverKind};
use rhumbly_store::{CallDefinition, StoreError, StoredReference};

pub(super) fn policy<'a>(
    state: &mut State<'_, '_>,
    owners: &mut Owners,
    reference: &'a StoredReference,
    enclosing: Option<&CallDefinition>,
    definitions: &[CallDefinition],
) -> Result<Targets<'a>, StoreError> {
    let policy = if reference.receiver == ReceiverKind::Expression {
        match reference.receiver_type.as_deref() {
            Some(name) => Targets::RustReceiver(name),
            None => Targets::Name,
        }
    } else {
        let (owner, member) = owners.names(state, Language::Rust, enclosing)?;
        Targets::RustOwn { owner, member }
    };
    Ok(
        if definitions
            .iter()
            .any(|definition| policy.allows(definition))
        {
            policy
        } else {
            Targets::Name
        },
    )
}
