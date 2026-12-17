-- Phase 6 Cycle 2: progress, ratings and per-item preferences belong to a profile.
--
-- profile_id NULL is the account's main profile, the same as sessions.active_profile_id. Postgres 14
-- has no NULLS NOT DISTINCT, so each table keys on profile_key instead: the profile's id, or the
-- user's id for the main profile. Both are random UUIDs, so a profile_key names one profile of one
-- user. Existing rows have no profile_id, so they stay with the main profile. Deleting a profile
-- deletes its state.

ALTER TABLE playback_progress
    ADD COLUMN profile_id UUID REFERENCES user_profiles(id) ON DELETE CASCADE,
    ADD COLUMN profile_key UUID GENERATED ALWAYS AS (COALESCE(profile_id, user_id)) STORED,
    -- When the write was made on the device. A write older than this one is ignored, so a phone
    -- or car that syncs late cannot rewind a newer position.
    ADD COLUMN client_updated_at TIMESTAMPTZ;
UPDATE playback_progress SET client_updated_at = updated_at;
ALTER TABLE playback_progress
    ALTER COLUMN client_updated_at SET NOT NULL,
    ALTER COLUMN client_updated_at SET DEFAULT NOW(),
    DROP CONSTRAINT playback_progress_pkey,
    ADD PRIMARY KEY (profile_key, item_id);
CREATE INDEX playback_progress_profile_recent_idx ON playback_progress (profile_key, last_played_at DESC);
CREATE INDEX playback_progress_profile_idx ON playback_progress (profile_id) WHERE profile_id IS NOT NULL;

ALTER TABLE user_item_ratings
    ADD COLUMN profile_id UUID REFERENCES user_profiles(id) ON DELETE CASCADE,
    ADD COLUMN profile_key UUID GENERATED ALWAYS AS (COALESCE(profile_id, user_id)) STORED;
ALTER TABLE user_item_ratings
    DROP CONSTRAINT user_item_ratings_pkey,
    ADD PRIMARY KEY (profile_key, item_id);
CREATE INDEX user_item_ratings_profile_idx ON user_item_ratings (profile_id) WHERE profile_id IS NOT NULL;

ALTER TABLE user_item_prefs
    ADD COLUMN profile_id UUID REFERENCES user_profiles(id) ON DELETE CASCADE,
    ADD COLUMN profile_key UUID GENERATED ALWAYS AS (COALESCE(profile_id, user_id)) STORED;
ALTER TABLE user_item_prefs
    DROP CONSTRAINT user_item_prefs_pkey,
    ADD PRIMARY KEY (profile_key, item_id);
CREATE INDEX user_item_prefs_profile_idx ON user_item_prefs (profile_id) WHERE profile_id IS NOT NULL;
