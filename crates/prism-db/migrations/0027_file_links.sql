-- A player holds one private file URL for a whole film. Keep it valid across a worker restart.
CREATE TABLE file_links (
    session_id UUID PRIMARY KEY,
    token_hash BYTEA NOT NULL,
    auth_session_id UUID NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    profile_id UUID REFERENCES user_profiles(id) ON DELETE CASCADE,
    library_id UUID NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    media_file_id UUID NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX file_links_sign_in_idx ON file_links (auth_session_id);
CREATE INDEX file_links_expiry_idx ON file_links (expires_at);
