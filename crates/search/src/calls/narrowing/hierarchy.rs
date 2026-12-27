mod chain;

use super::{in_global_namespace, typed::Typed};
use crate::calls::{folds_case, state::State};
use chain::{Level, arities_agree, folded};
use rhumbly_core::{
    ANY_EXTENSION_RECEIVER, Language, ReceiverKind, SymbolKind, split_arity, split_global,
};
use rhumbly_store::{CallDefinition, ExtractionState, StoreError, SymbolQuery};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
};

pub(in crate::calls) use chain::Chain;

const MAX_DEPTH: u8 = 8;
const MAX_NAMES: usize = 64;
const NEAREST_CAP: usize = 4096;

#[derive(Default)]
pub(super) struct Hierarchy {
    pub(super) members: super::members::Members,
    /// Whether each full PHP class name looked up is declared.
    pub(super) classes: BTreeMap<String, super::written_class::Declared>,
    names: BTreeMap<(String, Language, Option<u8>), Rc<TypeName>>,
    bases: BTreeMap<(i64, u32), Rc<Vec<String>>>,
    nearest: BTreeMap<NearestKey, Option<u8>>,
}

/// Type name, language, arity, whether the walk starts at its bases, and the method name.
type NearestKey = (String, Language, Option<u8>, bool, String);

#[derive(Default)]
struct TypeName {
    // Bare name to written arity. Two bases that share a name and disagree on arity make it unknown.
    bases: BTreeMap<String, Option<u8>>,
    resolved: bool,
    uncertain: bool,
    // A definition that is not a plain PHP class: users or subclasses may add members.
    open: bool,
}

impl Hierarchy {
    /// The nearest level of the type's chain that defines the method. `definitions` are all of
    /// one name. Callers ask once per call and target, and a popular name has hundreds of each.
    pub(super) fn nearest(
        &mut self,
        typed: &Typed<'_>,
        chain: &Chain,
        definitions: &[CallDefinition],
    ) -> Option<u8> {
        let method = folded(&definitions.first()?.symbol.name, chain.fold);
        let key = (
            typed.name.to_owned(),
            typed.language,
            typed.arity,
            typed.receiver == ReceiverKind::SuperLike,
            method,
        );
        if let Some(level) = self.nearest.get(&key) {
            return *level;
        }
        let level = chain.nearest(definitions);
        if self.nearest.len() < NEAREST_CAP {
            self.nearest.insert(key, level);
        }
        level
    }

    pub(super) fn chain(
        &mut self,
        state: &mut State<'_, '_>,
        language: Language,
        name: &str,
        arity: Option<u8>,
        super_like: bool,
    ) -> Result<Chain, StoreError> {
        let fold = folds_case(language);
        let root_name = folded(name, fold);
        let mut chain = Chain {
            levels: BTreeMap::from([(
                root_name.clone(),
                Level {
                    depth: 0,
                    arity,
                    resolved: false,
                },
            )]),
            external_receivers: BTreeSet::new(),
            resolved: false,
            closed: false,
            complete: true,
            uncertain: false,
            fold,
        };
        let mut pending = VecDeque::from([(root_name.clone(), arity, 0, false)]);
        while let Some((name, arity, level, rewalk)) = pending.pop_front() {
            let Some(found) = self.lookup(state, language, &name, arity)? else {
                chain.uncertain = true;
                break;
            };
            if let Some(known) = chain.levels.get_mut(&name) {
                known.resolved = found.resolved;
            }
            if level == 0 && !rewalk {
                chain.resolved = found.resolved;
                chain.closed = found.resolved && !found.open;
            }
            chain.complete &= found.resolved;
            chain.uncertain |= found.uncertain;
            for (base, base_arity) in &found.bases {
                if let Some(known) = chain.levels.get_mut(base) {
                    // The name was reached at two arities and only one was walked. Walk it again
                    // with an unknown arity, which reads the bases of every arity of the name.
                    if known.merge(*base_arity) {
                        pending.push_back((base.clone(), None, known.depth, true));
                    }
                    continue;
                }
                if level == MAX_DEPTH || chain.levels.len() == MAX_NAMES {
                    chain.uncertain = true;
                    continue;
                }
                chain.levels.insert(
                    base.clone(),
                    Level {
                        depth: level + 1,
                        arity: *base_arity,
                        resolved: false,
                    },
                );
                pending.push_back((base.clone(), *base_arity, level + 1, false));
            }
        }
        if super_like {
            chain.levels.remove(&root_name);
        }
        chain.complete &= !chain.uncertain;
        Ok(chain)
    }

    /// An incomplete chain has unknown ancestors, so an extension on a type outside the repo
    /// may still apply to it. A complete chain has none.
    ///
    /// External receivers are recorded by bare name and matched without their arity. That
    /// over-approximates: an extension on an external `Foo<T>` is admitted for an incomplete
    /// chain that merely reaches some `Foo`. It is safe because it only keeps an extension
    /// candidate that the chain could not rule out; it never excludes one, and it applies only
    /// when the chain is already incomplete.
    pub(super) fn admit_external_extensions(
        &mut self,
        state: &mut State<'_, '_>,
        language: Language,
        chain: &mut Chain,
        definitions: &[CallDefinition],
    ) -> Result<(), StoreError> {
        if chain.complete {
            return Ok(());
        }
        for receiver in definitions
            .iter()
            .filter_map(|definition| definition.extension_receiver.as_deref())
        {
            let (bare, arity) = split_arity(receiver);
            let name = folded(bare, chain.fold);
            if receiver == ANY_EXTENSION_RECEIVER || chain.reaches(&name, arity) {
                continue;
            }
            match self.lookup(state, language, &name, arity)? {
                Some(found) if found.resolved => {}
                Some(_) => {
                    chain.external_receivers.insert(name);
                }
                None => break,
            }
        }
        Ok(())
    }

    fn lookup(
        &mut self,
        state: &mut State<'_, '_>,
        language: Language,
        name: &str,
        arity: Option<u8>,
    ) -> Result<Option<Rc<TypeName>>, StoreError> {
        if state.stopped() {
            return Ok(None);
        }
        let key = (name.to_owned(), language, arity);
        if let Some(found) = self.names.get(&key) {
            return Ok(Some(Rc::clone(found)));
        }
        // A `\Name` key walks only repo types declared in the global namespace, which have no
        // namespace container.
        let (bare, global) = split_global(name);
        let query = SymbolQuery {
            name: bare,
            ignore_case: folds_case(language),
            kinds: SymbolKind::BASE_TYPES,
        };
        let scan = state
            .snapshot
            .definitions(&query, Some(language), state.limits().count_cap + 1);
        let Some(scan) = state.guard(scan)? else {
            return Ok(None);
        };
        state.note_lookup(
            scan.cap_hit,
            "candidate_cap",
            scan.omitted_paths,
            scan.invalid,
        );
        let mut found = TypeName {
            uncertain: scan.cap_hit || scan.omitted_paths > 0 || scan.invalid > 0,
            ..TypeName::default()
        };
        // Types of the same name with a different known arity are other types.
        for row in scan.definitions.iter().filter(|row| {
            arities_agree(row.type_arity, arity)
                && (!global || in_global_namespace(row.symbol.container.as_deref()))
        }) {
            if !self.add_definition(state, row, &mut found, language)? {
                return Ok(None);
            }
        }
        if !state.charge_lookup(name.len() + size_of::<TypeName>()) {
            return Ok(None);
        }
        let found = Rc::new(found);
        self.names.insert(key, Rc::clone(&found));
        Ok(Some(found))
    }

    fn add_definition(
        &mut self,
        state: &mut State<'_, '_>,
        row: &CallDefinition,
        found: &mut TypeName,
        language: Language,
    ) -> Result<bool, StoreError> {
        let fold = folds_case(language);
        if state.stopped() {
            return Ok(false);
        }
        if state.ground.definition(row).is_none() {
            found.uncertain = true;
            return Ok(true);
        }
        found.resolved = true;
        found.open |= language == Language::Php && state.ground.is_open_declaration(row);
        found.uncertain |= row.status != ExtractionState::Ok;
        let Some(bases) = self.symbol_bases(state, row)? else {
            return Ok(false);
        };
        for base in bases.iter() {
            let (bare, base_arity) = split_arity(base);
            if bare.is_empty() {
                found.uncertain = true;
                continue;
            }
            let normalized = folded(bare, fold);
            if let Some(known) = found.bases.get_mut(&normalized) {
                if *known != base_arity {
                    *known = None;
                }
                continue;
            }
            // A single name can represent more base names than a whole chain can visit.
            if found.bases.len() == MAX_NAMES {
                found.uncertain = true;
                break;
            }
            if !state.charge_lookup(size_of::<String>() + normalized.len()) {
                return Ok(false);
            }
            found.bases.insert(normalized, base_arity);
        }
        Ok(true)
    }

    fn symbol_bases(
        &mut self,
        state: &mut State<'_, '_>,
        row: &CallDefinition,
    ) -> Result<Option<Rc<Vec<String>>>, StoreError> {
        let key = (row.extraction_id, row.ordinal);
        if let Some(bases) = self.bases.get(&key) {
            return Ok(Some(Rc::clone(bases)));
        }
        let result = state.snapshot.type_bases(key.0, key.1);
        let Some(bases) = state.guard(result)? else {
            return Ok(None);
        };
        if !state.charge_lookup(
            size_of::<(i64, u32, Vec<String>)>()
                + bases
                    .iter()
                    .map(|base| size_of::<String>() + base.len())
                    .sum::<usize>(),
        ) {
            return Ok(None);
        }
        let bases = Rc::new(bases);
        self.bases.insert(key, Rc::clone(&bases));
        Ok(Some(bases))
    }
}
