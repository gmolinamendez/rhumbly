-- Keep the covering lookup key tied to the exact content and extraction row.
CREATE UNIQUE INDEX content_hash_id ON content (hash, id);

CREATE TABLE import_fact (
    file_hash  BLOB NOT NULL,
    content_id INTEGER NOT NULL,
    extractor  TEXT NOT NULL,
    target     TEXT NOT NULL CHECK (length(target) BETWEEN 1 AND 1024),
    alias      TEXT CHECK (alias IS NULL OR length(alias) BETWEEN 1 AND 1024),
    start_byte INTEGER NOT NULL CHECK (start_byte >= 0),
    end_byte   INTEGER NOT NULL CHECK (end_byte > start_byte),
    certainty  TEXT NOT NULL CHECK (certainty = 'explicit'),
    PRIMARY KEY (file_hash, extractor, start_byte, end_byte, target),
    FOREIGN KEY (file_hash, content_id) REFERENCES content (hash, id) ON DELETE CASCADE,
    FOREIGN KEY (content_id, extractor) REFERENCES extraction (content_id, extractor) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- The clustered primary key covers (file_hash, extractor) reads including alias/certainty.
CREATE INDEX import_fact_by_extraction ON import_fact (content_id, extractor);
