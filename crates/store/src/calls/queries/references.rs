use super::*;

impl CallSnapshot<'_> {
    /// Selects calls whose callee name matches, ranked before they expand to paths.
    ///
    /// At most `limit` name-index rows are read, and the case filter runs afterwards so
    /// rejected rows still count against the limit. Sites are ordered by exact spelling,
    /// path bytes, start byte and ordinal, globally only within the examined rows.
    pub fn references(
        &self,
        name: &str,
        ignore_case: bool,
        language: Option<Language>,
        limit: usize,
    ) -> Result<ReferenceScan, StoreError> {
        let mut scan = ReferenceScan::default();
        let mut found = Vec::new();
        let mut statement = self.connection.prepare_cached(
            &REFERENCE_ROWS
                .replace("{projection}", REFERENCE_PROJECTION)
                .replace("{LANGUAGE_PREDICATE}", LANGUAGE_PREDICATE),
        )?;
        let mut selected = statement.query(params![
            name,
            self.extractors,
            language.map(Language::as_str),
            i64::try_from(limit)?,
            self.generation.id,
        ])?;
        while let Some(row) = selected.next()? {
            scan.examined += 1;
            match ReferenceRow::decode(row) {
                Ok(decoded) if ignore_case || decoded.reference.name == name => {
                    found.push(decoded);
                }
                Ok(_) => {}
                Err(_) => scan.invalid += 1,
            }
        }
        let expansion = expand(
            self.connection,
            self.generation.id,
            &found,
            limit,
            |row| row.extraction_id,
            ReferenceRow::at,
        )?;
        scan.sites = expansion.items;
        scan.sites.sort_by_cached_key(|site| site_order(site, name));
        scan.cap_hit = scan.examined == limit || scan.sites.len() == limit;
        scan.omitted_paths = expansion.omitted_paths;
        Ok(scan)
    }

    /// Reads calls in ordinal order using one primary-key range scan.
    /// Use an extraction ID returned by a definition lookup in this snapshot.
    pub fn by_extraction(
        &self,
        extraction_id: i64,
        limit: usize,
    ) -> Result<ExtractionScan, StoreError> {
        let sql = format!(
            "SELECT {} FROM reference r
             JOIN extraction e ON e.id = r.extraction_id
             WHERE r.extraction_id = ?1
               AND EXISTS (
                   SELECT 1 FROM content c
                   JOIN file f ON f.content_hash = c.hash
                   WHERE c.id = e.content_id AND f.generation_id = ?2
                     AND {LANGUAGE_PREDICATE})
             ORDER BY r.ordinal LIMIT ?3",
            rows::reference_select_columns()
        );
        let sql = sql.replace("{LANGUAGE_PREDICATE}", LANGUAGE_PREDICATE);
        let mut statement = self.connection.prepare_cached(&sql)?;
        let mut rows = statement.query(params![
            extraction_id,
            self.generation.id,
            i64::try_from(limit)?
        ])?;
        let mut scan = ExtractionScan::default();
        while let Some(row) = rows.next()? {
            match decode_reference(row) {
                Ok(reference) => scan.references.push(reference),
                Err(_) => scan.invalid += 1,
            }
        }
        Ok(scan)
    }
}

fn site_order(site: &CallReference, name: &str) -> (bool, RelativePath, u64, i64, u32) {
    (
        site.reference.name != name,
        site.path.clone(),
        site.reference.range.start(),
        site.extraction_id,
        site.ordinal,
    )
}
