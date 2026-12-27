-- Names bound by imports and offered by exports in one file (TypeScript, JavaScript, Python),
-- and the import row proven by lexical scoping for a call's callee (`f()`) or receiver (`u.f()`).
-- `local` is the name bound in the file (NULL if none); `exported` is the offered name ('*' for
-- `export * from`, NULL if not exported); `imported` is the name in the module ('*' for the module
-- itself); `module` is the specifier as written (NULL for a name declared in this file).
CREATE TABLE import_name (
    extraction_id INTEGER NOT NULL REFERENCES extraction(id) ON DELETE CASCADE,
    ordinal       INTEGER NOT NULL CHECK (ordinal >= 0 AND ordinal < 4096),
    local         TEXT CHECK (local IS NULL OR length(local) BETWEEN 1 AND 1024),
    exported      TEXT CHECK (exported IS NULL OR length(exported) BETWEEN 1 AND 1024),
    imported      TEXT NOT NULL CHECK (length(imported) BETWEEN 1 AND 1024),
    module        TEXT CHECK (module IS NULL OR length(module) BETWEEN 1 AND 1024),
    start_byte    INTEGER NOT NULL CHECK (start_byte >= 0),
    end_byte      INTEGER NOT NULL CHECK (end_byte > start_byte),
    CHECK (local IS NOT NULL OR exported IS NOT NULL),
    CHECK (local IS NULL OR local <> '*'),
    CHECK (exported IS NOT '*' OR (imported = '*' AND local IS NULL AND module IS NOT NULL)),
    CHECK (module IS NOT NULL OR (local IS NULL AND imported <> '*')),
    PRIMARY KEY (extraction_id, ordinal)
) STRICT, WITHOUT ROWID;

-- 1 only when every name that the file exports is represented in `import_name`, or has a value that
-- nothing can link to. Imports that are not modelled leave their calls without an import_ordinal.
ALTER TABLE extraction ADD COLUMN import_names_complete INTEGER NOT NULL DEFAULT 0
    CHECK (import_names_complete IN (0, 1));

-- Ordinal in `import_name` proven by lexical scoping for a call (`f()`) or receiver (`u.f()`).
-- NULL means not proven, another kind of call, or a row from an older extractor.
ALTER TABLE reference ADD COLUMN import_ordinal INTEGER
    CHECK (import_ordinal IS NULL
           OR (import_ordinal >= 0 AND import_ordinal < 4096
               AND kind = 'call' AND receiver IN ('none', 'expression')
               AND plain_scope IS NULL));
