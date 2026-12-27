-- A NULL minimum means unknown. With a known minimum, a NULL maximum means unbounded.
ALTER TABLE symbol ADD COLUMN param_min INTEGER
    CHECK (param_min IS NULL OR (param_min BETWEEN 0 AND 255 AND kind IN ('method','function','constructor')));
ALTER TABLE symbol ADD COLUMN param_max INTEGER
    CHECK (param_max IS NULL OR (param_min IS NOT NULL AND param_max BETWEEN param_min AND 255));
-- A NULL argument count means unknown.
ALTER TABLE reference ADD COLUMN argument_count INTEGER
    CHECK (argument_count IS NULL OR argument_count BETWEEN 0 AND 255);
