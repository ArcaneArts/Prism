-- Phase 5 Cycle 9: per-user, per-item playback preferences (audiobook/podcast speed & skip silence).

CREATE TABLE IF NOT EXISTS user_item_prefs (
    user_id       UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    item_id       UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    playback_rate DOUBLE PRECISION,
    skip_silence  BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, item_id)
);
