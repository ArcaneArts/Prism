-- When each user last started playing a playlist: orders the "recently used" shelf in Listen > Music.
CREATE TABLE playlist_plays (
    playlist_id UUID NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    played_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (playlist_id, user_id)
);
CREATE INDEX playlist_plays_user_idx ON playlist_plays (user_id, played_at DESC);
