CREATE TABLE upload_completions (
    upload_id UUID PRIMARY KEY REFERENCES upload_sessions(id) ON DELETE CASCADE,
    source_object_id UUID NOT NULL UNIQUE REFERENCES source_objects(id) ON DELETE CASCADE,
    request_digest BYTEA NOT NULL CHECK (octet_length(request_digest) = 32),
    published_version TEXT,
    item_ids UUID[]
);
