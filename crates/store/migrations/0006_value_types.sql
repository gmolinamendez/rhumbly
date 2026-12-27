-- The path encoding is validated before insertion by one shared decoder; the CHECK bounds
-- the stored form. Member value types apply to members, never to type declarations.
ALTER TABLE reference ADD COLUMN receiver_path TEXT
    CHECK (receiver_path IS NULL OR (length(receiver_path) BETWEEN 1 AND 1024 AND receiver = 'expression'));
ALTER TABLE symbol ADD COLUMN value_type TEXT
    CHECK (value_type IS NULL OR (length(value_type) BETWEEN 1 AND 1024
           AND kind IN ('field', 'property', 'method', 'function', 'constant', 'static')));
