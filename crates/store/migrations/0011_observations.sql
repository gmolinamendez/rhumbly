CREATE TABLE generation_extractor (
    generation_id INTEGER NOT NULL REFERENCES generation(id) ON DELETE CASCADE,
    extractor     TEXT NOT NULL CHECK (length(extractor) BETWEEN 1 AND 128),
    PRIMARY KEY (generation_id, extractor)
) STRICT;

CREATE TABLE observation (
    id             INTEGER PRIMARY KEY,
    snapshot_id    INTEGER NOT NULL REFERENCES generation(id) ON DELETE CASCADE,
    evidence_kind  TEXT NOT NULL CHECK (evidence_kind = 'observed_runtime'),
    kind           TEXT NOT NULL CHECK (kind = 'span'),
    extractor      TEXT NOT NULL CHECK (length(extractor) BETWEEN 1 AND 128),
    trace_source   TEXT NOT NULL CHECK (length(trace_source) BETWEEN 1 AND 256),
    trace_digest   BLOB NOT NULL CHECK (length(trace_digest) = 32),
    span_id        TEXT NOT NULL CHECK (length(span_id) BETWEEN 1 AND 64),
    parent_span_id TEXT CHECK (parent_span_id IS NULL OR length(parent_span_id) <= 64),
    span_name      TEXT NOT NULL CHECK (length(span_name) BETWEEN 1 AND 512),
    source_id      TEXT CHECK (source_id IS NULL OR length(source_id) <= 4096),
    target_id      TEXT CHECK (target_id IS NULL OR length(target_id) <= 4096),
    file_path      TEXT CHECK (file_path IS NULL OR length(file_path) <= 4096),
    file_hash      BLOB CHECK (file_hash IS NULL OR length(file_hash) = 32),
    start_byte     INTEGER CHECK (start_byte IS NULL OR start_byte >= 0),
    end_byte       INTEGER CHECK (end_byte IS NULL OR end_byte > start_byte),
    line           INTEGER CHECK (line IS NULL OR line > 0),
    certainty      TEXT NOT NULL CHECK (certainty IN ('inferred', 'candidate', 'unresolved')),
    span_count     INTEGER NOT NULL CHECK (span_count > 0),
    first_seen_ns  INTEGER NOT NULL CHECK (first_seen_ns >= 0),
    last_seen_ns   INTEGER NOT NULL CHECK (last_seen_ns >= first_seen_ns),
    redactions     INTEGER NOT NULL CHECK (redactions >= 0),
    CHECK ((start_byte IS NULL) = (end_byte IS NULL)),
    CHECK (file_path IS NOT NULL OR (file_hash IS NULL AND start_byte IS NULL))
) STRICT;

CREATE UNIQUE INDEX observation_trace_span
    ON observation (snapshot_id, trace_digest, span_id);
CREATE INDEX observation_recent
    ON observation (first_seen_ns DESC, id DESC);
