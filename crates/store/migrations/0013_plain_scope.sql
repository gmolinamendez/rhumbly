-- What the scopes of a file prove about a call without a receiver. 'file': the name is the file's
-- only function of that name. 'package' (Go): the file does not bind the name, so it belongs to
-- the package. NULL means not proven, another kind of call, or a row from an older extractor.
ALTER TABLE reference ADD COLUMN plain_scope TEXT
    CHECK (plain_scope IS NULL
           OR (plain_scope IN ('file', 'package') AND kind = 'call' AND receiver = 'none'));
