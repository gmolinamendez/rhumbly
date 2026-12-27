use super::*;

mod references;

impl CallSnapshot<'_> {
    /// Selects definitions matching name and kind, ranked before they expand to paths.
    ///
    /// At most `limit` rows are read and `limit` definitions returned. The order is
    /// exact spelling, path bytes, start byte, then ordinal; it is global only within
    /// the examined rows, as for `rhumbly symbol`.
    pub fn definitions(
        &self,
        query: &SymbolQuery<'_>,
        language: Option<Language>,
        limit: usize,
    ) -> Result<DefinitionScan, StoreError> {
        let decoded = symbol_rows(
            self.connection,
            self.generation.id,
            query,
            &self.extractors,
            language,
            limit,
        )?;
        let row_cap_hit = decoded.len() == limit;
        let (found, invalid): (Vec<_>, Vec<_>) = decoded.into_iter().partition(Result::is_ok);
        let found: Vec<_> = found.into_iter().flatten().collect();
        let expansion = expand(
            self.connection,
            self.generation.id,
            &found,
            limit,
            |row| row.extraction_id,
            SymbolRow::call_definition,
        )?;
        let mut definitions = expansion.items;
        definitions.sort_by_cached_key(|definition| definition_order(definition, query.name));
        Ok(DefinitionScan {
            cap_hit: row_cap_hit || definitions.len() == limit,
            definitions,
            omitted_paths: expansion.omitted_paths,
            invalid: invalid.len(),
        })
    }

    /// Definitions whose declared value type names `name` in `language`.
    ///
    /// The match is the plain stored type: the exact name, a PHP global `\name`, or a C# name
    /// with an arity suffix. `name` must already satisfy `valid_value_type`, so it has no GLOB
    /// metacharacters. At most `limit` rows are read. `cap_hit` means that limit was reached.
    /// A zero limit reads nothing and does not count as a cap.
    pub fn value_type_definitions(
        &self,
        language: Language,
        name: &str,
        limit: usize,
    ) -> Result<DefinitionScan, StoreError> {
        if limit == 0 {
            return Ok(DefinitionScan::default());
        }
        debug_assert!(
            rhumbly_core::valid_value_type(name),
            "value type lookup requires a plain type name"
        );
        let sql = VALUE_TYPE_DEFINITIONS.replace("{LANGUAGE_PREDICATE}", LANGUAGE_PREDICATE);
        let mut statement = self.connection.prepare_cached(&sql)?;
        let mut rows = statement.query(params![
            self.generation.id,
            language.as_str(),
            self.extractors,
            name,
            format!("\\{name}"),
            format!("{name}`[0-9]*"),
            i64::try_from(limit)?,
        ])?;
        let mut scan = DefinitionScan::default();
        while let Some(row) = rows.next()? {
            let published = PublishedPath {
                path: RelativePath::new(row.get::<_, String>("path")?)?,
                hash: ContentHash::new(row.get("content_hash")?),
            };
            match SymbolRow::decode(row) {
                Ok(decoded) => scan.definitions.push(decoded.call_definition(&published)),
                Err(_) => scan.invalid += 1,
            }
        }
        scan.cap_hit = scan.definitions.len() + scan.invalid == limit;
        Ok(scan)
    }

    /// Methods and constructors whose container is the type's qualified name, in a file that also
    /// declares that type.
    ///
    /// The sibling declaration must match `declaration` in the same extraction. A container string
    /// alone, such as an impl block with no type declaration, does not qualify. Paths in `excluded`
    /// are omitted. At most `limit` rows are read. `cap_hit` means that limit was reached. A zero
    /// limit reads nothing and does not count as a cap.
    pub fn partial_type_members(
        &self,
        language: Language,
        declaration: PartialTypeQuery<'_>,
        excluded: &[&str],
        limit: usize,
    ) -> Result<DefinitionScan, StoreError> {
        if limit == 0 {
            return Ok(DefinitionScan::default());
        }
        let excluded = bound_json_array(self.connection, excluded)?;
        let sql = PARTIAL_TYPE_MEMBERS.replace("{LANGUAGE_PREDICATE}", LANGUAGE_PREDICATE);
        let mut statement = self.connection.prepare_cached(&sql)?;
        let mut rows = statement.query(params![
            self.generation.id,
            language.as_str(),
            self.extractors,
            declaration.qualified_name,
            declaration.kind.as_str(),
            declaration.name,
            declaration.container,
            excluded,
            i64::try_from(limit)?,
        ])?;
        let mut scan = DefinitionScan::default();
        while let Some(row) = rows.next()? {
            let published = PublishedPath {
                path: RelativePath::new(row.get::<_, String>("path")?)?,
                hash: ContentHash::new(row.get("content_hash")?),
            };
            match SymbolRow::decode(row) {
                Ok(decoded) => scan.definitions.push(decoded.call_definition(&published)),
                Err(_) => scan.invalid += 1,
            }
        }
        scan.cap_hit = scan.definitions.len() + scan.invalid == limit;
        Ok(scan)
    }

    /// Lists the definitions of one published path in source order, outer definitions first.
    ///
    /// At most `limit` rows are read; `cap_hit` reports that the limit was reached. Rows that
    /// violate the definition contract are counted in `invalid` and skipped.
    pub fn file_definitions(
        &self,
        path: &RelativePath,
        language: Language,
        limit: usize,
    ) -> Result<DefinitionScan, StoreError> {
        let mut statement = self.connection.prepare_cached(FILE_DEFINITIONS)?;
        let mut rows = statement.query(params![
            self.generation.id,
            path.as_str(),
            language.as_str(),
            self.extractors,
            i64::try_from(limit)?,
        ])?;
        let mut scan = DefinitionScan::default();
        while let Some(row) = rows.next()? {
            let published = PublishedPath {
                path: path.clone(),
                hash: ContentHash::new(row.get("content_hash")?),
            };
            match SymbolRow::decode(row) {
                Ok(decoded) => scan.definitions.push(decoded.call_definition(&published)),
                Err(_) => scan.invalid += 1,
            }
        }
        scan.cap_hit = scan.definitions.len() + scan.invalid == limit;
        Ok(scan)
    }

    /// Counts definition paths for `query`, stopping at `limit`.
    pub fn count_definitions(
        &self,
        query: &SymbolQuery<'_>,
        language: Option<Language>,
        limit: usize,
    ) -> Result<usize, StoreError> {
        let kinds = crate::symbols::bound_kinds(self.connection, query)?;
        let count: i64 = self
            .connection
            .prepare_cached(&symbol_count_query())?
            .query_row(
                params![
                    query.name,
                    query.ignore_case,
                    self.extractors,
                    kinds,
                    language.map(Language::as_str),
                    i64::try_from(limit)?,
                    self.generation.id,
                ],
                |row| row.get(0),
            )?;
        Ok(usize::try_from(count)?)
    }
}

type DefinitionOrder = (bool, RelativePath, Option<u64>, i64, u32);

fn definition_order(definition: &CallDefinition, name: &str) -> DefinitionOrder {
    (
        definition.symbol.name != name,
        definition.symbol.path.clone(),
        definition.symbol.range.map(ByteRange::start),
        definition.extraction_id,
        definition.ordinal,
    )
}
