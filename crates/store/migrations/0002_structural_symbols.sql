-- Derived cache tables (content, extraction, symbol) are rebuildable from source;
-- a later migration may DROP and recreate them. Every symbol row is a syntactic
-- definition with certainty `explicit`; non-explicit facts must live in other tables.

CREATE TABLE content (
    id   INTEGER PRIMARY KEY,
    hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32),
    size INTEGER NOT NULL CHECK (size >= 0)
) STRICT;

INSERT INTO content (hash, size)
SELECT content_hash, MIN(size) FROM file
WHERE content_hash IS NOT NULL GROUP BY content_hash;

-- Serves symbol lookup (hash, published generation) and GC existence probes.
CREATE INDEX file_by_content_hash ON file (content_hash, generation_id);

-- The 'timeout' status is reserved. Wall-clock timeouts are retried and are not persisted.
CREATE TABLE extraction (
    id           INTEGER PRIMARY KEY,
    content_id   INTEGER NOT NULL REFERENCES content(id) ON DELETE CASCADE,
    extractor    TEXT NOT NULL CHECK (length(extractor) BETWEEN 1 AND 128),
    language     TEXT NOT NULL CHECK (length(language) BETWEEN 1 AND 32
                                      AND language NOT GLOB '*[^a-z0-9_]*'),
    status       TEXT NOT NULL CHECK (status IN ('ok', 'partial', 'failed', 'timeout')),
    error_nodes  INTEGER NOT NULL DEFAULT 0 CHECK (error_nodes >= 0),
    symbol_count INTEGER NOT NULL DEFAULT 0 CHECK (symbol_count >= 0),
    UNIQUE (content_id, extractor),
    CHECK (status <> 'ok' OR error_nodes = 0),
    CHECK (status IN ('ok', 'partial') OR symbol_count = 0)
) STRICT;

CREATE TABLE symbol (
    extraction_id  INTEGER NOT NULL REFERENCES extraction(id) ON DELETE CASCADE,
    ordinal        INTEGER NOT NULL CHECK (ordinal >= 0 AND ordinal < 1048576),
    parent_ordinal INTEGER CHECK (parent_ordinal IS NULL
                                  OR (parent_ordinal >= 0 AND parent_ordinal < ordinal)),
    kind           TEXT NOT NULL CHECK (length(kind) BETWEEN 1 AND 32
                                        AND kind NOT GLOB '*[^a-z_]*'),
    name           TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 1024),
    container      TEXT CHECK (container IS NULL OR length(container) BETWEEN 1 AND 4096),
    start_byte     INTEGER NOT NULL CHECK (start_byte >= 0),
    end_byte       INTEGER NOT NULL CHECK (end_byte > start_byte),
    name_start     INTEGER NOT NULL CHECK (name_start >= start_byte),
    name_end       INTEGER NOT NULL CHECK (name_end > name_start AND name_end <= end_byte),
    PRIMARY KEY (extraction_id, ordinal)
) STRICT, WITHOUT ROWID;

-- Single case-insensitive name index; exact-case is a residual filter.
CREATE INDEX symbol_by_name ON symbol (name COLLATE NOCASE);
