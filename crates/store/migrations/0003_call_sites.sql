-- Derived cache table (rebuildable from source). Every row is a syntactic call
-- site with certainty `explicit`; caller->target links and other non-explicit
-- facts must live in other tables. No FK from enclosing_ordinal to symbol: its
-- child key is not an index prefix of the PK, so cascades would full-scan this
-- table. The invariant is enforced in Rust before the write transaction.

CREATE TABLE reference (
    extraction_id     INTEGER NOT NULL REFERENCES extraction(id) ON DELETE CASCADE,
    ordinal           INTEGER NOT NULL CHECK (ordinal >= 0 AND ordinal < 4194304),
    kind              TEXT NOT NULL CHECK (length(kind) BETWEEN 1 AND 32
                                           AND kind NOT GLOB '*[^a-z_]*'),
    name              TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 1024),
    qualifier         TEXT CHECK (qualifier IS NULL OR length(qualifier) BETWEEN 1 AND 4096),
    receiver          TEXT NOT NULL CHECK (length(receiver) BETWEEN 1 AND 32
                                           AND receiver NOT GLOB '*[^a-z_]*'),
    enclosing_ordinal INTEGER CHECK (enclosing_ordinal IS NULL
                                     OR (enclosing_ordinal >= 0 AND enclosing_ordinal < 1048576)),
    start_byte        INTEGER NOT NULL CHECK (start_byte >= 0),
    end_byte          INTEGER NOT NULL CHECK (end_byte > start_byte),
    name_start        INTEGER NOT NULL CHECK (name_start >= start_byte),
    name_end          INTEGER NOT NULL CHECK (name_end > name_start AND name_end <= end_byte),
    CHECK (qualifier IS NULL OR receiver = 'path'),
    PRIMARY KEY (extraction_id, ordinal)
) STRICT, WITHOUT ROWID;

-- Single case-insensitive name index; exact-case is a residual filter.
CREATE INDEX reference_by_name ON reference (name COLLATE NOCASE);

ALTER TABLE extraction ADD COLUMN reference_count INTEGER NOT NULL DEFAULT 0
    CHECK (reference_count >= 0 AND (status IN ('ok', 'partial') OR reference_count = 0));
