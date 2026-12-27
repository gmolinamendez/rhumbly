ALTER TABLE reference ADD COLUMN receiver_type TEXT
    CHECK (receiver_type IS NULL OR (length(receiver_type) BETWEEN 1 AND 1024 AND receiver = 'expression'));
