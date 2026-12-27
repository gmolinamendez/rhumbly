use super::{CallDefinition, CallSnapshot, DefinitionScan};
use crate::{
    StoreError,
    lookup::{LANGUAGE_PREDICATE, PublishedPath},
    symbols::SymbolRow,
};
use rhumbly_core::{ContentHash, Language, RelativePath, with_arity};
use rusqlite::{Params, params};

const COLUMNS: &str = "s.kind, s.name, s.container, s.start_byte, s.end_byte,
    s.name_start, s.name_end, e.extractor, e.language, e.id, s.ordinal,
    e.status, s.extension_receiver, s.value_type, s.param_min, s.param_max,
    s.type_arity, NULL AS owner_type_arity, f.content_hash, f.path";

impl CallSnapshot<'_> {
    /// Finds declarations with a written base hint matching this type's name and known arity.
    /// Results are scoped to the pinned generation and ordered by published path and source.
    pub fn derived_types(
        &self,
        base: &CallDefinition,
        language: Language,
        limit: usize,
    ) -> Result<DefinitionScan, StoreError> {
        let name = &base.symbol.name;
        let global = (language == Language::Php && base.symbol.container.is_none())
            .then(|| format!("\\{name}"));
        let sql = format!(
            "SELECT DISTINCT {COLUMNS}
             FROM file f
             JOIN content c ON c.hash = f.content_hash
             JOIN extraction e ON e.content_id = c.id
             JOIN symbol_base b ON b.extraction_id = e.id
             JOIN symbol s ON s.extraction_id = e.id AND s.ordinal = b.symbol_ordinal
             WHERE f.generation_id = ?1 AND e.language = ?2
               AND e.extractor IN (SELECT value FROM json_each(?3))
               AND e.status IN ('ok', 'partial') AND {LANGUAGE_PREDICATE}
               AND (b.name = ?4 OR b.name = ?5
                     OR (?2 = 'php' AND (b.name = ?4 COLLATE NOCASE OR b.name = ?6 COLLATE NOCASE))
                     OR (?2 = 'csharp' AND ?7 AND substr(b.name, 1, length(?4) + 1) = ?4 || '`'))
             ORDER BY f.path, s.start_byte, s.ordinal LIMIT ?8"
        );
        self.implementation_rows(
            &sql,
            params![
                self.generation.id,
                language.as_str(),
                self.extractors,
                name,
                with_arity(name, base.type_arity),
                global,
                base.type_arity.is_none(),
                i64::try_from(limit)?,
            ],
            limit,
        )
    }

    /// Finds the declaring parent of a row returned from the pinned snapshot.
    pub fn implementation_owner(
        &self,
        member: &CallDefinition,
    ) -> Result<Option<CallDefinition>, StoreError> {
        let sql = format!(
            "SELECT {COLUMNS} FROM symbol m
             JOIN symbol s ON s.extraction_id = m.extraction_id AND s.ordinal = m.parent_ordinal
             JOIN extraction e ON e.id = s.extraction_id
            JOIN content c ON c.id = e.content_id
            JOIN file f ON f.generation_id = ?1 AND f.path = ?2 AND f.content_hash = c.hash
             WHERE m.extraction_id = ?3 AND m.ordinal = ?4"
        );
        Ok(self
            .implementation_rows(
                &sql,
                params![
                    self.generation.id,
                    member.symbol.path.as_str(),
                    member.extraction_id,
                    member.ordinal,
                ],
                1,
            )?
            .definitions
            .into_iter()
            .next())
    }

    /// Finds same-named methods directly owned by this indexed declaration.
    pub fn implementation_members(
        &self,
        owner: &CallDefinition,
        name: &str,
        limit: usize,
    ) -> Result<DefinitionScan, StoreError> {
        let sql = format!(
            "SELECT {COLUMNS} FROM symbol s
             JOIN extraction e ON e.id = s.extraction_id
            JOIN content c ON c.id = e.content_id
            JOIN file f ON f.generation_id = ?1 AND f.path = ?2 AND f.content_hash = c.hash
             WHERE s.extraction_id = ?3 AND s.parent_ordinal = ?4 AND s.kind = 'method'
               AND (s.name = ?5 OR (e.language = 'php' AND s.name = ?5 COLLATE NOCASE))
             ORDER BY s.start_byte, s.ordinal LIMIT ?6"
        );
        self.implementation_rows(
            &sql,
            params![
                self.generation.id,
                owner.symbol.path.as_str(),
                owner.extraction_id,
                owner.ordinal,
                name,
                i64::try_from(limit)?,
            ],
            limit,
        )
    }

    fn implementation_rows(
        &self,
        sql: &str,
        args: impl Params,
        limit: usize,
    ) -> Result<DefinitionScan, StoreError> {
        let mut statement = self.connection.prepare_cached(sql)?;
        let mut rows = statement.query(args)?;
        let mut scan = DefinitionScan::default();
        while let Some(row) = rows.next()? {
            let path = PublishedPath {
                path: RelativePath::new(row.get::<_, String>("path")?)?,
                hash: ContentHash::new(row.get("content_hash")?),
            };
            match SymbolRow::decode(row) {
                Ok(decoded) => scan.definitions.push(decoded.call_definition(&path)),
                Err(_) => scan.invalid += 1,
            }
        }
        scan.cap_hit = scan.definitions.len() + scan.invalid == limit;
        Ok(scan)
    }
}
