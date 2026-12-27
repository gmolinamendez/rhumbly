//! Bounded name lookups.
//!
//! Rows are ranked and capped by extraction before they expand to published paths, so identical
//! content published at thousands of paths cannot multiply the work of a lookup.

use crate::{GenerationId, StoreError};
use rhumbly_core::{ContentHash, RelativePath};
use rusqlite::{Connection, params};
use std::collections::{HashMap, hash_map::Entry};

/// Most published paths read for the content of one extraction.
pub(crate) const MAX_PATHS_PER_CONTENT: usize = 1_000;

// Match language_for_path's ASCII extension folding. The character before the
// extension dot excludes bare dotfiles, including dotfiles in subdirectories.
// Apply this before LIMIT because files may share hashes across languages.
pub(crate) const LANGUAGE_PREDICATE: &str = "CASE e.language
    WHEN 'rust' THEN lower(f.path) GLOB '*[^/].rs'
    WHEN 'csharp' THEN lower(f.path) GLOB '*[^/].cs'
    WHEN 'php' THEN lower(f.path) GLOB '*[^/].php' OR lower(f.path) GLOB '*[^/].phtml'
    WHEN 'typescript' THEN lower(f.path) GLOB '*[^/].ts' OR lower(f.path) GLOB '*[^/].tsx'
        OR lower(f.path) GLOB '*[^/].mts' OR lower(f.path) GLOB '*[^/].cts'
    WHEN 'javascript' THEN lower(f.path) GLOB '*[^/].js' OR lower(f.path) GLOB '*[^/].jsx'
        OR lower(f.path) GLOB '*[^/].mjs' OR lower(f.path) GLOB '*[^/].cjs'
    WHEN 'python' THEN lower(f.path) GLOB '*[^/].py' OR lower(f.path) GLOB '*[^/].pyi'
    WHEN 'go' THEN lower(f.path) GLOB '*[^/].go'
    ELSE 0 END";

/// Name, extractor and language predicates shared by every definition lookup.
///
/// Parameters: `?1` name, `?2` ASCII case folding, `?3` extractor JSON array, `?4` kind JSON array,
/// `?5` optional language, `?7` generation. Rows are selected from `symbol s` and `extraction e`.
pub(crate) const SYMBOL_ROW_FILTER: &str = "s.name = ?1 COLLATE NOCASE AND (?2 = 1 OR s.name = ?1)
     AND e.extractor IN (SELECT value FROM json_each(?3))
     AND e.status IN ('ok', 'partial')
     AND (?4 = '[]' OR s.kind IN (SELECT value FROM json_each(?4)))
     AND (?5 IS NULL OR e.language = ?5)";

/// Definition rows ranked before any path expansion: exact spelling first, then extraction order.
pub(crate) fn symbol_rows_query() -> String {
    format!(
        "SELECT s.kind, s.name, s.container, s.start_byte, s.end_byte, s.name_start, s.name_end,
                e.extractor, e.language, e.id, s.ordinal, e.status, s.extension_receiver, s.value_type, s.param_min, s.param_max, s.type_arity,
                (SELECT o.type_arity FROM symbol o WHERE o.extraction_id = s.extraction_id AND o.ordinal = s.parent_ordinal) AS owner_type_arity
         FROM symbol s CROSS JOIN extraction e ON e.id = s.extraction_id
         WHERE {SYMBOL_ROW_FILTER}
           AND EXISTS (
               SELECT 1 FROM content c
               JOIN file f ON f.content_hash = c.hash
               WHERE c.id = e.content_id AND f.generation_id = ?7
                 AND {LANGUAGE_PREDICATE})
         ORDER BY (s.name = ?1) DESC, s.extraction_id, s.ordinal
         LIMIT ?6"
    )
}

/// Counts definition paths without materializing them. Parameter `?6` is the count cap.
pub(crate) fn symbol_count_query() -> String {
    format!(
        "SELECT count(*) FROM (
             SELECT 1 FROM symbol s
             CROSS JOIN extraction e ON e.id = s.extraction_id
             CROSS JOIN content c ON c.id = e.content_id
             CROSS JOIN file f ON f.content_hash = c.hash
             WHERE {SYMBOL_ROW_FILTER} AND f.generation_id = ?7 AND {LANGUAGE_PREDICATE}
             LIMIT ?6)"
    )
}

/// A path published in the pinned generation for one extraction's content.
pub(crate) struct PublishedPath {
    pub(crate) path: RelativePath,
    pub(crate) hash: ContentHash,
}

/// Items built from rows and published paths.
pub(crate) struct Expansion<T> {
    /// Items in row order, then path order, at most the requested limit.
    pub(crate) items: Vec<T>,
    /// Extractions whose published paths exceeded [`MAX_PATHS_PER_CONTENT`].
    pub(crate) omitted_paths: usize,
}

const PATHS_QUERY: &str = "SELECT f.path, f.content_hash FROM extraction e
     CROSS JOIN content c ON c.id = e.content_id
     CROSS JOIN file f ON f.content_hash = c.hash
     WHERE e.id = ?1 AND f.generation_id = ?2 AND {LANGUAGE_PREDICATE}
     ORDER BY f.path COLLATE BINARY LIMIT ?3";

/// Reads the published paths of one extraction's content, at most the per-content cap plus one.
fn read_paths(
    connection: &Connection,
    generation: GenerationId,
    extraction_id: i64,
) -> Result<Vec<PublishedPath>, StoreError> {
    let sql = PATHS_QUERY.replace("{LANGUAGE_PREDICATE}", LANGUAGE_PREDICATE);
    let mut statement = connection.prepare_cached(&sql)?;
    let mut selected = statement.query(params![
        extraction_id,
        generation,
        i64::try_from(MAX_PATHS_PER_CONTENT + 1)?
    ])?;
    let mut found = Vec::new();
    while let Some(path) = selected.next()? {
        found.push(PublishedPath {
            path: RelativePath::new(path.get::<_, String>(0)?)?,
            hash: ContentHash::new(path.get(1)?),
        });
    }
    Ok(found)
}

/// Expands rows to the published paths of their extraction's content, in row order.
///
/// Paths are those of the pinned generation whose extension matches the extraction's language.
pub(crate) fn expand<R, T>(
    connection: &Connection,
    generation: GenerationId,
    rows: &[R],
    limit: usize,
    extraction_id: impl Fn(&R) -> i64,
    build: impl Fn(&R, &PublishedPath) -> T,
) -> Result<Expansion<T>, StoreError> {
    let mut expanded: HashMap<i64, Vec<PublishedPath>> = HashMap::new();
    let mut items = Vec::new();
    let mut omitted_paths = 0;
    'rows: for row in rows {
        let id = extraction_id(row);
        let paths = match expanded.entry(id) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let mut found = read_paths(connection, generation, id)?;
                if found.len() > MAX_PATHS_PER_CONTENT {
                    found.truncate(MAX_PATHS_PER_CONTENT);
                    omitted_paths += 1;
                }
                entry.insert(found)
            }
        };
        for path in paths.iter() {
            if items.len() == limit {
                break 'rows;
            }
            items.push(build(row, path));
        }
    }
    Ok(Expansion {
        items,
        omitted_paths,
    })
}
