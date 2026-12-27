CREATE TABLE semantic_index (
    id             INTEGER PRIMARY KEY,
    extractor      TEXT NOT NULL UNIQUE CHECK (length(extractor) BETWEEN 1 AND 128),
    tool_name      TEXT CHECK (tool_name IS NULL OR length(tool_name) BETWEEN 1 AND 128),
    tool_version   TEXT CHECK (tool_version IS NULL OR length(tool_version) BETWEEN 1 AND 128),
    imported_at_ms INTEGER NOT NULL CHECK (imported_at_ms >= 0),
    revision       TEXT CHECK (revision IS NULL OR (
        length(revision) IN (40, 64) AND revision NOT GLOB '*[^0-9a-f]*'
    )),
    status         TEXT NOT NULL CHECK (status IN ('ok', 'partial')),
    skipped_count  INTEGER NOT NULL DEFAULT 0 CHECK (skipped_count >= 0)
) STRICT;

CREATE TABLE semantic_symbol_name (
    index_id    INTEGER NOT NULL REFERENCES semantic_index(id) ON DELETE CASCADE,
    symbol_id   INTEGER NOT NULL CHECK (symbol_id >= 0),
    scip_symbol TEXT NOT NULL CHECK (length(scip_symbol) BETWEEN 1 AND 65536),
    PRIMARY KEY (index_id, symbol_id),
    UNIQUE (index_id, scip_symbol)
) STRICT;

CREATE TABLE semantic_symbol (
    id         INTEGER PRIMARY KEY,
    index_id   INTEGER NOT NULL REFERENCES semantic_index(id) ON DELETE CASCADE,
    symbol_id  INTEGER NOT NULL CHECK (symbol_id >= 0),
    file_hash  BLOB NOT NULL CHECK (length(file_hash) = 32),
    start_byte INTEGER NOT NULL CHECK (start_byte >= 0),
    end_byte   INTEGER NOT NULL CHECK (end_byte > start_byte),
    FOREIGN KEY (index_id, symbol_id) REFERENCES semantic_symbol_name(index_id, symbol_id) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED,
    UNIQUE (index_id, symbol_id, file_hash, start_byte, end_byte)
) STRICT;

CREATE INDEX semantic_symbol_by_file_range
    ON semantic_symbol (index_id, file_hash, start_byte, end_byte);
CREATE INDEX semantic_symbol_by_symbol_id
    ON semantic_symbol (index_id, symbol_id);

CREATE TABLE semantic_edge (
    id               INTEGER PRIMARY KEY,
    index_id         INTEGER NOT NULL REFERENCES semantic_index(id) ON DELETE CASCADE,
    ordinal          INTEGER NOT NULL CHECK (ordinal >= 0),
    source_file_hash BLOB NOT NULL CHECK (length(source_file_hash) = 32),
    source_start     INTEGER NOT NULL CHECK (source_start >= 0),
    source_end       INTEGER NOT NULL CHECK (source_end > source_start),
    source_symbol_id INTEGER CHECK (source_symbol_id IS NULL OR source_symbol_id >= 0),
    target_symbol_id INTEGER NOT NULL CHECK (target_symbol_id >= 0),
    target_file_hash BLOB CHECK (target_file_hash IS NULL OR length(target_file_hash) = 32),
    target_start     INTEGER CHECK (target_start IS NULL OR target_start >= 0),
    target_end       INTEGER CHECK (target_end IS NULL OR target_end > target_start),
    kind             TEXT NOT NULL CHECK (kind IN ('reference', 'call', 'implementation', 'type_definition')),
    certainty        TEXT NOT NULL CHECK (certainty IN ('verified_static', 'explicit', 'inferred', 'candidate', 'unresolved')),
    CHECK (
        (target_file_hash IS NULL AND target_start IS NULL AND target_end IS NULL)
        OR (target_file_hash IS NOT NULL AND target_start IS NOT NULL AND target_end IS NOT NULL)
    ),
    CHECK (certainty <> 'unresolved' OR target_file_hash IS NULL),
    FOREIGN KEY (index_id, source_symbol_id) REFERENCES semantic_symbol_name(index_id, symbol_id) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (index_id, target_symbol_id) REFERENCES semantic_symbol_name(index_id, symbol_id) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED,
    UNIQUE (index_id, ordinal)
) STRICT;

CREATE INDEX semantic_edge_by_target_symbol
    ON semantic_edge (index_id, target_symbol_id, kind);
CREATE INDEX semantic_edge_by_target_file
    ON semantic_edge (index_id, target_file_hash, target_start, target_end, kind)
    WHERE target_file_hash IS NOT NULL;
CREATE INDEX semantic_edge_by_source_file
    ON semantic_edge (index_id, source_file_hash, source_start, source_end, kind);
CREATE INDEX semantic_edge_by_source_symbol
    ON semantic_edge (index_id, source_symbol_id, kind)
    WHERE source_symbol_id IS NOT NULL;
