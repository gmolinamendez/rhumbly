use crate::calls::narrowing::{in_global_namespace, last_segment, namespace_of};
use rhumbly_core::{ANY_EXTENSION_RECEIVER, GLOBAL_MARKER, split_arity, split_global};
use rhumbly_store::CallDefinition;
use std::collections::{BTreeMap, BTreeSet};

/// A type name reached by the walk, keyed by its bare name. An unknown arity keeps every repo
/// type of that name.
#[derive(Clone, Copy)]
pub(super) struct Level {
    pub(super) depth: u8,
    pub(super) arity: Option<u8>,
    /// The lookup at this arity found a repo type. Only a level with a known arity can be
    /// unresolved because of it: the same name may exist at other arities.
    pub(super) resolved: bool,
}

/// A hint and a type agree unless both arities are known and differ.
pub(super) fn arities_agree(left: Option<u8>, right: Option<u8>) -> bool {
    left.zip(right).is_none_or(|(left, right)| left == right)
}

pub(in crate::calls) struct Chain {
    pub(super) levels: BTreeMap<String, Level>,
    // Extension receivers outside the repo: an unresolved ancestor of the chain may be one.
    pub(super) external_receivers: BTreeSet<String>,
    pub(in crate::calls::narrowing) resolved: bool,
    // The root type is only plain, non-abstract PHP classes, so it adds no members elsewhere.
    pub(in crate::calls::narrowing) closed: bool,
    pub(in crate::calls::narrowing) complete: bool,
    // Missing (external) names and unreliable repo evidence have different fallback rules.
    pub(in crate::calls::narrowing) uncertain: bool,
    pub(super) fold: bool,
}

impl Chain {
    /// Bare names of the types the walk reached, by distance and then by name.
    pub(in crate::calls::narrowing) fn nearest_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .levels
            .iter()
            .map(|(name, level)| (level.depth, split_global(name).0.to_owned()))
            .collect();
        names.sort();
        names.into_iter().map(|(_, name)| name).collect()
    }

    /// Whether the walk reached a type of this name that the arity does not rule out.
    pub(super) fn reaches(&self, name: &str, arity: Option<u8>) -> bool {
        self.levels
            .get(name)
            .is_some_and(|level| arities_agree(level.arity, arity))
    }

    pub(in crate::calls::narrowing) fn nearest(
        &self,
        definitions: &[CallDefinition],
    ) -> Option<u8> {
        definitions
            .iter()
            .filter_map(|definition| self.level(definition))
            .min()
    }

    pub(in crate::calls::narrowing) fn level(&self, definition: &CallDefinition) -> Option<u8> {
        let container = definition.symbol.container.as_deref()?;
        let name = folded(last_segment(container)?, self.fold);
        // A type with no namespace in its container is declared in the global namespace, which is
        // also what a `\Name` hint walks. A namespaced type of the same name never matches that key.
        let global =
            in_global_namespace(namespace_of(container)).then(|| format!("{GLOBAL_MARKER}{name}"));
        [Some(&name), global.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|key| self.levels.get(key))
            // A member of `Foo<T>` is not a member of the external type `Foo<int, int>`.
            .filter(|level| level.arity.is_none() || level.resolved)
            // Same-named containers of another known arity (`Policy` and `Policy<T>`) are other types.
            .filter(|level| arities_agree(level.arity, definition.owner_type_arity))
            .map(|level| level.depth)
            .min()
    }

    pub(in crate::calls::narrowing) fn matches_extension(
        &self,
        definition: &CallDefinition,
    ) -> bool {
        definition
            .extension_receiver
            .as_deref()
            .is_some_and(|receiver| {
                let (bare, arity) = split_arity(receiver);
                let name = folded(bare, self.fold);
                receiver == ANY_EXTENSION_RECEIVER
                    || self.reaches(&name, arity)
                    || self.external_receivers.contains(&name)
            })
    }
}

impl Level {
    /// Widens a known arity to unknown when another arity disagrees. Returns whether the level
    /// widened and so needs another walk; an unknown arity already covers every arity.
    pub(super) fn merge(&mut self, arity: Option<u8>) -> bool {
        let widened = self.arity.is_some() && self.arity != arity;
        if widened {
            self.arity = None;
        }
        widened
    }
}

pub(super) fn folded(name: &str, fold: bool) -> String {
    if fold {
        name.to_ascii_lowercase()
    } else {
        name.to_owned()
    }
}
