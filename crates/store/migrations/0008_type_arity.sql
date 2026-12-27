-- The number of type parameters a C# type declares. A NULL value means unknown: older
-- extractors, PHP and Rust never record it. Hint columns keep their TEXT types; a C# hint may
-- end in a single `N arity suffix that the write path validates.
ALTER TABLE symbol ADD COLUMN type_arity INTEGER
    CHECK (type_arity IS NULL OR (type_arity BETWEEN 0 AND 63
           AND kind IN ('class', 'struct', 'interface', 'record', 'delegate', 'enum')));
