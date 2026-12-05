-- Movie series: what TMDB said about a movie's box set, and when it was last asked, so existing
-- libraries are backfilled once without asking again on every start.
ALTER TABLE movie_details
    ADD COLUMN tmdb_collection_id TEXT,
    ADD COLUMN collection_checked_at TIMESTAMPTZ;
