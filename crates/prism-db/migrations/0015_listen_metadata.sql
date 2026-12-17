-- Phase 6 Cycle 5: online metadata for audiobooks, podcasts and lyrics.
--
-- One cached answer per question a provider was asked (`itunes_podcast` + a show's name), so a
-- hundred episodes of one show ask iTunes once, and a name nobody knows isn't asked again on
-- every scan. `result` is NULL when the provider had nothing.
CREATE TABLE provider_lookups (
    provider TEXT NOT NULL,
    lookup_key TEXT NOT NULL,
    result JSONB,
    fetched_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (provider, lookup_key)
);

-- Where a track's lyrics came from (`file` or `lrclib`) and when LRCLIB was last asked, so a
-- track LRCLIB doesn't know is asked again only after a while. Audiobook narrators, series and
-- ASINs already have columns in `audiobook_details`; podcast provider ids live in
-- `media_items.external_ids`.
ALTER TABLE music_track_details ADD COLUMN lyrics_source TEXT;
ALTER TABLE music_track_details ADD COLUMN lyrics_checked_at TIMESTAMPTZ;
UPDATE music_track_details SET lyrics_source = 'file'
 WHERE COALESCE(lyrics_lrc, '') <> '' OR COALESCE(lyrics_text, '') <> '';
