-- Derived cache only. A failed render has a retry deadline instead of either image.
CREATE TABLE movie_thumbnails (
    poster_id UUID PRIMARY KEY REFERENCES content_artifacts(id) ON DELETE CASCADE,
    recipe SMALLINT NOT NULL,
    source_path TEXT NOT NULL,
    source_size BIGINT NOT NULL,
    source_mtime_ns BIGINT,
    thumbnail_id UUID REFERENCES content_artifacts(id) ON DELETE CASCADE,
    preview_jpeg BYTEA CHECK (octet_length(preview_jpeg) BETWEEN 1 AND 1023),
    retry_after TIMESTAMPTZ,
    CHECK ((thumbnail_id IS NULL) = (preview_jpeg IS NULL)),
    CHECK ((thumbnail_id IS NULL) = (retry_after IS NOT NULL))
);

CREATE INDEX movie_poster_idx ON media_items (poster_artifact_id)
    WHERE item_kind = 'movie' AND poster_artifact_id IS NOT NULL;
