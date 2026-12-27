-- Type-only symbol identity is checked before insertion. The extraction key
-- serves both ordinal lookups and cascade deletes.
CREATE TABLE symbol_base (
    extraction_id  INTEGER NOT NULL REFERENCES extraction(id) ON DELETE CASCADE,
    symbol_ordinal INTEGER NOT NULL CHECK (symbol_ordinal >= 0 AND symbol_ordinal < 1048576),
    position       INTEGER NOT NULL CHECK (position >= 0 AND position < 64),
    name           TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 1024),
    PRIMARY KEY (extraction_id, symbol_ordinal, position)
) STRICT, WITHOUT ROWID;

ALTER TABLE symbol ADD COLUMN extension_receiver TEXT
    CHECK (extension_receiver IS NULL OR (length(extension_receiver) BETWEEN 1 AND 1024 AND kind = 'method'));
