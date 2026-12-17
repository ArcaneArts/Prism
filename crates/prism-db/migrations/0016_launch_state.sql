-- Phase 6 Cycle 7: resume on launch.
--
-- What the app showed and had open when it last ran (mode, section, pages, and the audio, video or
-- book that was open), per profile and device. The app keeps a copy locally; this one lets a fresh
-- install or a cleared browser pick up where the profile left off. `state` belongs to the client.
-- profile_key is the profile's id, or the user's id for the main profile (as in 0013).
CREATE TABLE launch_states (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    profile_id UUID REFERENCES user_profiles(id) ON DELETE CASCADE,
    profile_key UUID GENERATED ALWAYS AS (COALESCE(profile_id, user_id)) STORED,
    device_id TEXT NOT NULL,
    platform TEXT NOT NULL,
    state JSONB NOT NULL,
    -- When the device saved it; an older write is ignored.
    client_updated_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (profile_key, device_id)
);
CREATE INDEX launch_states_recent_idx ON launch_states (profile_key, client_updated_at DESC);
