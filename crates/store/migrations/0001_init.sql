CREATE TABLE generation (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    revision      TEXT CHECK (revision IS NULL OR (
        length(revision) IN (40, 64) AND revision NOT GLOB '*[^0-9a-f]*'
    )),
    created_at_ms INTEGER NOT NULL,
    file_count    INTEGER NOT NULL DEFAULT 0 CHECK (file_count >= 0)
) STRICT;

CREATE TABLE file (
    generation_id INTEGER NOT NULL REFERENCES generation(id) ON DELETE CASCADE,
    path          TEXT NOT NULL CHECK (
        length(path) > 0 AND substr(path, 1, 1) <> '/' AND instr(path, char(0)) = 0
    ),
    size          INTEGER NOT NULL CHECK (size >= 0),
    mtime_ns      INTEGER NOT NULL,
    content_hash  BLOB CHECK (content_hash IS NULL OR length(content_hash) = 32),
    file_state    TEXT NOT NULL CHECK (file_state IN ('hashed', 'oversized', 'unstable')),
    CHECK ((file_state = 'hashed') = (content_hash IS NOT NULL)),
    PRIMARY KEY (generation_id, path)
) STRICT, WITHOUT ROWID;

CREATE TABLE published (
    singleton     INTEGER PRIMARY KEY CHECK (singleton = 1),
    generation_id INTEGER NOT NULL REFERENCES generation(id) ON DELETE RESTRICT
) STRICT;

CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT, WITHOUT ROWID;
