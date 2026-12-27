use super::{hierarchy::Hierarchy, imported::ImportCache, last_segment, plain::PackageNames};
use crate::calls::state::State;
use rhumbly_core::{Language, SymbolKind};
use rhumbly_store::{CallDefinition, ExtractionState, StoreError};
use std::{collections::BTreeMap, rc::Rc};

const CACHE_CAP: usize = 1024;
pub(super) const MAX_ENCLOSING_TYPES: u32 = 8;

/// Names of the types and members around a call, cached per extraction-local identity.
#[derive(Default)]
pub(in crate::calls) struct Owners {
    types: BTreeMap<(i64, u32), Rc<Vec<String>>>,
    static_imports: BTreeMap<i64, bool>,
    scoped_heads: BTreeMap<(String, String), bool>,
    pub(super) hierarchy: Hierarchy,
    pub(super) package_names: PackageNames,
    pub(super) imports: ImportCache,
}

impl Owners {
    /// Names of the base types of `owner`, the nearest first.
    pub(in crate::calls) fn base_names(
        &mut self,
        state: &mut State<'_, '_>,
        language: Language,
        owner: &CallDefinition,
    ) -> Result<Vec<String>, StoreError> {
        let name = &owner.symbol.name;
        let chain = self
            .hierarchy
            .chain(state, language, name, owner.type_arity, true)?;
        Ok(chain.nearest_names())
    }

    /// The type that owns the enclosing definition and the definition's own qualified name.
    pub(super) fn names(
        &mut self,
        state: &mut State<'_, '_>,
        language: Language,
        enclosing: Option<&CallDefinition>,
    ) -> Result<(Option<String>, Option<String>), StoreError> {
        let Some(definition) = enclosing else {
            return Ok((None, None));
        };
        let symbol = &definition.symbol;
        let container = symbol.container.as_deref();
        let member = Some(match container {
            Some(container) => format!("{container}.{}", symbol.name),
            None => symbol.name.clone(),
        });
        let owner = match symbol.kind {
            SymbolKind::Method
            | SymbolKind::Constructor
            | SymbolKind::Property
            | SymbolKind::Field
            | SymbolKind::Event
            | SymbolKind::Constant => container.map(str::to_owned),
            // Only local functions require a parent walk.
            SymbolKind::Function if language == Language::CSharp => {
                let Some(types) = self.enclosing_types(state, definition)? else {
                    return Ok((None, member));
                };
                types.first().cloned()
            }
            SymbolKind::Class
            | SymbolKind::Struct
            | SymbolKind::Record
            | SymbolKind::Interface
            | SymbolKind::Trait
            | SymbolKind::Enum
            | SymbolKind::Impl => member.clone(),
            _ => None,
        };
        Ok((owner, member))
    }

    /// Types around the definition, nearest first. None when the query was interrupted.
    pub(super) fn enclosing_types(
        &mut self,
        state: &mut State<'_, '_>,
        definition: &CallDefinition,
    ) -> Result<Option<Rc<Vec<String>>>, StoreError> {
        let key = (definition.extraction_id, definition.ordinal);
        if let Some(types) = self.types.get(&key) {
            return Ok(Some(Rc::clone(types)));
        }
        // Fetch one extra type to detect a capped walk when proving a scoped head.
        let found = state
            .snapshot
            .enclosing_types(key.0, key.1, MAX_ENCLOSING_TYPES + 1);
        let Some(types) = state.guard(found)? else {
            return Ok(None);
        };
        let types = Rc::new(types);
        if self.types.len() < CACHE_CAP {
            self.types.insert(key, Rc::clone(&types));
        }
        Ok(Some(types))
    }

    pub(super) fn scoped_head(
        &mut self,
        state: &mut State<'_, '_>,
        enclosing: Option<&CallDefinition>,
        name: &str,
    ) -> Result<bool, StoreError> {
        let Some(definition) =
            enclosing.filter(|definition| definition.status == ExtractionState::Ok)
        else {
            return Ok(false);
        };
        let Some(types) = self.enclosing_types(state, definition)? else {
            return Ok(false);
        };
        if types.is_empty() || types.len() > MAX_ENCLOSING_TYPES as usize {
            return Ok(false);
        }
        for owner in types.iter() {
            if state.stopped() || !self.scope_clear(state, owner, name)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn scope_clear(
        &mut self,
        state: &mut State<'_, '_>,
        owner: &str,
        name: &str,
    ) -> Result<bool, StoreError> {
        let key = (owner.to_owned(), name.to_owned());
        if let Some(clear) = self.scoped_heads.get(&key) {
            return Ok(*clear);
        }
        let Some(owner_name) = last_segment(owner) else {
            return Ok(false);
        };
        let chain = self
            .hierarchy
            // Enclosing types are looked up without a written arity on purpose (spec C7 E7), so
            // every repo type of the name is checked for a shadowing member.
            .chain(state, Language::CSharp, owner_name, None, false)?;
        let clear = chain.complete && self.hierarchy.members.scope_clear(state, &chain, name)?;
        if self.scoped_heads.len() < CACHE_CAP {
            if !state
                .charge_lookup(size_of::<((String, String), bool)>() + owner.len() + name.len())
            {
                return Ok(false);
            }
            self.scoped_heads.insert(key, clear);
        }
        Ok(clear)
    }

    /// Whether the definition's file may import static members (C# `using static`).
    pub(super) fn imports_static_members(
        &mut self,
        state: &mut State<'_, '_>,
        definition: &CallDefinition,
    ) -> bool {
        if let Some(imports) = self.static_imports.get(&definition.extraction_id) {
            return *imports;
        }
        let imports = state.ground.imports_static_members(definition);
        if self.static_imports.len() < CACHE_CAP {
            self.static_imports
                .insert(definition.extraction_id, imports);
        }
        imports
    }
}
