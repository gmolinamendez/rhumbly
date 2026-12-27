//! Bounded lookups for the declared values that connect receiver path members.

use super::{definition_bytes, hierarchy::Chain, same};
use crate::calls::state::State;
use rhumbly_core::{Language, PathMember, SymbolKind, valid_value_type};
use rhumbly_store::{CallDefinition, DefinitionScan, ExtractionState, StoreError, SymbolQuery};
use std::{collections::BTreeMap, rc::Rc};

#[derive(Default)]
pub(super) struct Members {
    rows: BTreeMap<(String, Language, MemberKind), Rc<DefinitionScan>>,
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum MemberKind {
    Method,
    Value,
    Any,
}

impl Members {
    fn lookup(
        &mut self,
        state: &mut State<'_, '_>,
        language: Language,
        name: &str,
        kind: MemberKind,
    ) -> Result<Option<Rc<DefinitionScan>>, StoreError> {
        if state.stopped() {
            return Ok(None);
        }
        let fold = language == Language::Php && kind == MemberKind::Method;
        let name = if fold {
            name.to_ascii_lowercase()
        } else {
            name.to_owned()
        };
        let key = (name, language, kind);
        if let Some(rows) = self.rows.get(&key) {
            return Ok(Some(Rc::clone(rows)));
        }
        let query = SymbolQuery {
            name: &key.0,
            ignore_case: fold,
            kinds: match kind {
                MemberKind::Method => &[SymbolKind::Method],
                MemberKind::Value => &[SymbolKind::Field, SymbolKind::Property],
                MemberKind::Any => &[],
            },
        };
        let result =
            state
                .snapshot
                .definitions(&query, Some(language), state.limits().count_cap + 1);
        let Some(scan) = state.guard(result)? else {
            return Ok(None);
        };
        // A capped member scan disables narrowing and preserves the name-match candidates.
        state.note_lookup(false, "candidate_cap", scan.omitted_paths, scan.invalid);
        let bytes = size_of::<DefinitionScan>()
            + key.0.len()
            + scan.definitions.iter().map(definition_bytes).sum::<usize>();
        if !state.charge_lookup(bytes) {
            return Ok(None);
        }
        let scan = Rc::new(scan);
        self.rows.insert(key, Rc::clone(&scan));
        Ok(Some(scan))
    }

    pub(super) fn no_php_magic(
        &mut self,
        state: &mut State<'_, '_>,
        chain: &Chain,
    ) -> Result<bool, StoreError> {
        for name in ["__call", "__callStatic"] {
            let Some(scan) = self.lookup(state, Language::Php, name, MemberKind::Method)? else {
                return Ok(false);
            };
            state.note_lookup(scan.cap_hit, "candidate_cap", 0, 0);
            if scan.cap_hit
                || scan.omitted_paths > 0
                || scan.invalid > 0
                || chain.nearest(&scan.definitions).is_some()
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn scope_clear(
        &mut self,
        state: &mut State<'_, '_>,
        chain: &Chain,
        name: &str,
    ) -> Result<bool, StoreError> {
        // A verbatim identifier can declare the same name with a different stored spelling.
        for spelling in [name, &format!("@{name}")] {
            let Some(scan) = self.lookup(state, Language::CSharp, spelling, MemberKind::Any)?
            else {
                return Ok(false);
            };
            if scan.cap_hit
                || scan.omitted_paths > 0
                || scan.invalid > 0
                || chain.nearest(&scan.definitions).is_some()
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn value_type(
        &mut self,
        state: &mut State<'_, '_>,
        language: Language,
        chain: &Chain,
        member: PathMember<'_>,
    ) -> Result<Option<String>, StoreError> {
        if member.awaited && language != Language::CSharp {
            return Ok(None);
        }
        // An unknown ancestor cannot hide a property declared directly on the receiver.
        // An unreliable scan can still miss a conflicting declaration at level zero.
        let direct_property_only = !chain.complete;
        if direct_property_only
            && (language != Language::Php || member.call || !chain.resolved || chain.uncertain)
        {
            return Ok(None);
        }
        let kind = if member.call {
            MemberKind::Method
        } else {
            MemberKind::Value
        };
        let Some(scan) = self.lookup(state, language, member.name, kind)? else {
            return Ok(None);
        };
        if scan.cap_hit
            || scan.omitted_paths > 0
            || scan.invalid > 0
            || scan
                .definitions
                .iter()
                .any(|row| row.status != ExtractionState::Ok)
        {
            return Ok(None);
        }
        let Some(level) = chain
            .nearest(&scan.definitions)
            .filter(|&level| !direct_property_only || level == 0)
        else {
            return Ok(None);
        };
        let nearest = scan
            .definitions
            .iter()
            .filter(|row| chain.level(row) == Some(level));
        Ok(agreed_value_type(
            state,
            language,
            nearest,
            direct_property_only,
            member.awaited && language == Language::CSharp,
        )
        .map(str::to_owned))
    }
}

fn agreed_value_type<'rows>(
    state: &mut State<'_, '_>,
    language: Language,
    rows: impl Iterator<Item = &'rows CallDefinition>,
    require_property: bool,
    awaited: bool,
) -> Option<&'rows str> {
    let mut agreed = None;
    for row in rows {
        if (require_property && row.symbol.kind != SymbolKind::Property)
            || state.stopped()
            || state.ground.definition(row).is_none()
        {
            return None;
        }
        let name = row.value_type.as_deref()?;
        let name = if awaited {
            rhumbly_core::awaited_value_type(name)?
        } else {
            valid_value_type(name).then_some(name)?
        };
        if agreed.is_some() && !same(agreed, Some(name), language == Language::Php) {
            return None;
        }
        agreed = Some(name);
    }
    agreed
}
