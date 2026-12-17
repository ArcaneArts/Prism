-- Phase 6 Cycle 4: each season's episode list as TMDB or TVmaze gives it, so a show's page can
-- list the aired episodes the library is missing.
--
-- Keyed by the provider's show id, so every library holding the show shares one copy. A season's
-- list is fetched when one of its episodes is identified and the stored copy is missing or more
-- than a week old. Extras need no schema: they are media_items of kind 'extra' whose parent_id
-- is their movie or show, and their kind label sits in external_ids.extra_label.

CREATE TABLE provider_season_episodes (
    provider TEXT NOT NULL,
    show_id TEXT NOT NULL,
    season_number INTEGER NOT NULL,
    -- [{"episode_number": 1, "title": "Pilot", "air_date": "2005-03-24"}, ...]
    episodes JSONB NOT NULL DEFAULT '[]'::jsonb,
    fetched_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (provider, show_id, season_number)
);
