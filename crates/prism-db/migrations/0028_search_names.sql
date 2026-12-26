-- Search by the people and shows behind a title, without minding accents.
--
-- What a name is compared by: lower case, no accents, plain quotes. Only built-in functions, so an
-- external database needs no further extension and a restore can rebuild the indexes.
CREATE FUNCTION prism_search_key(value TEXT) RETURNS TEXT
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE
        -- Plain ASCII, which most names are: a short query reads every title.
        WHEN octet_length(value) = char_length(value) THEN lower(value)
        ELSE lower(translate(
            regexp_replace(normalize(value, NFKD), '[\u0300-\u036f]', '', 'g'),
            'øØłŁđĐı’‘“”', 'oOlLdDi''''""'))
    END
$$;

-- Indexes only: no table is rewritten, and none is locked for longer than it takes to index it.
-- The first replaces the index on the exact title, which nothing else used.
CREATE INDEX media_items_search_key_idx ON media_items
    USING GIN (prism_search_key(title) gin_trgm_ops, prism_search_key(original_title) gin_trgm_ops);
DROP INDEX media_items_title_trgm_idx;
CREATE INDEX music_album_artist_idx ON music_album_details
    USING GIN (prism_search_key(artist_name) gin_trgm_ops);
CREATE INDEX music_track_artist_idx ON music_track_details
    USING GIN (prism_search_key(artist_name) gin_trgm_ops, prism_search_key(album_artist) gin_trgm_ops);
CREATE INDEX audiobook_people_idx ON audiobook_details
    USING GIN (prism_search_key(author) gin_trgm_ops, prism_search_key(narrator) gin_trgm_ops);
CREATE INDEX ebook_author_idx ON ebook_details
    USING GIN (prism_search_key(author) gin_trgm_ops);
CREATE INDEX podcast_episode_show_idx ON podcast_episode_details
    USING GIN (prism_search_key(show_name) gin_trgm_ops);

-- Audiobooks and podcasts used to count as finished at 95 %, an hour before the end of a long
-- book. The ones stopped with more than a minute left (or 5 % of a short episode) are unfinished
-- again, so they can be resumed where they were left.
UPDATE playback_progress pp SET completed = FALSE
FROM media_items mi
WHERE mi.id = pp.item_id AND pp.completed AND pp.position_ms > 0
  AND mi.item_kind IN ('audiobook', 'podcast_episode')
  AND mi.duration_ms - pp.position_ms > LEAST(60000, mi.duration_ms / 20);
