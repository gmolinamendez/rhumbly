-- The full name of a PHP class written before `::`, with `\` between namespace segments, as the
-- file's namespace and imports resolve it. A path receiver is that class. An expression receiver
-- with a receiver_path is a chain that starts from a static call on it. NULL means not recorded:
-- other languages, other receivers, and rows from older extractors. The qualifier keeps the
-- spelling in the source.
ALTER TABLE reference ADD COLUMN receiver_class TEXT
    CHECK (receiver_class IS NULL OR (length(receiver_class) BETWEEN 1 AND 1024
           AND (receiver = 'path' OR receiver = 'expression' AND receiver_path IS NOT NULL)));
