ALTER TABLE upload_sessions ADD COLUMN local_publication_digest BYTEA
    CHECK (octet_length(local_publication_digest) = 32);

CREATE INDEX upload_sessions_open_source_idx ON upload_sessions (target_source_id, relative_path)
    WHERE state IN ('pending', 'uploading', 'finalizing');
