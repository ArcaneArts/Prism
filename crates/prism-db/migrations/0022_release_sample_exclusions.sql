CREATE TABLE release_sample_exclusions (
    source_object_id UUID NOT NULL REFERENCES source_objects(id) ON DELETE CASCADE,
    library_id UUID NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    size_bytes BIGINT NOT NULL,
    etag_or_mtime TEXT,
    PRIMARY KEY (source_object_id, library_id)
);
