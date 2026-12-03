-- Prism Phase 3 PostgreSQL Schema: Watch Together, Playlists & Smart Playlists, Listening History,
-- Loudness Normalization, Highlights/Bookmarks/Notes, Bookshelves & Reading Goals, Collections,
-- Intro/Credits Markers, Parental/Kids Profiles, and opt-in AcoustID / Keyframe Fingerprints.

-- ---------------------------------------------------------------------------------------------
-- Content-rating ordering shared by every server-side parental enforcement query.
-- Unknown / unrated values rank 1000 so they are only visible to profiles that allow unrated media.
-- Mirrored by `prism_core::rating::rating_rank` (parity asserted by the prism-db integration suite).
-- ---------------------------------------------------------------------------------------------
CREATE OR REPLACE FUNCTION prism_rating_rank(rating TEXT) RETURNS INTEGER
LANGUAGE SQL IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE UPPER(REPLACE(REPLACE(TRIM(COALESCE(rating, '')), ' ', '-'), '_', '-'))
        WHEN 'TV-Y' THEN 0
        WHEN 'G' THEN 10
        WHEN 'U' THEN 10
        WHEN 'TV-G' THEN 10
        WHEN 'TV-Y7' THEN 10
        WHEN 'TV-Y7-FV' THEN 10
        WHEN 'PG' THEN 20
        WHEN 'TV-PG' THEN 20
        WHEN 'PG-13' THEN 30
        WHEN 'TV-14' THEN 30
        WHEN '12' THEN 30
        WHEN '12A' THEN 30
        WHEN 'R' THEN 40
        WHEN 'TV-MA' THEN 40
        WHEN '15' THEN 40
        WHEN '16' THEN 40
        WHEN 'NC-17' THEN 50
        WHEN '18' THEN 50
        WHEN 'X' THEN 50
        ELSE 1000
    END
$$;

-- Episodes and seasons inherit their show's rating when they carry none of their own.
CREATE VIEW media_item_effective_ratings AS
SELECT
    i.id AS item_id,
    COALESCE(
        NULLIF(TRIM(i.content_rating), ''),
        NULLIF(TRIM(p.content_rating), ''),
        NULLIF(TRIM(gp.content_rating), '')
    ) AS effective_rating
FROM media_items i
LEFT JOIN media_items p ON p.id = i.parent_id
LEFT JOIN media_items gp ON gp.id = p.parent_id;

-- ---------------------------------------------------------------------------------------------
-- Parental / Kids profiles
-- ---------------------------------------------------------------------------------------------
CREATE TABLE user_profiles (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    avatar TEXT,
    is_kids BOOLEAN NOT NULL DEFAULT FALSE,
    max_content_rating TEXT,
    allow_unrated BOOLEAN NOT NULL DEFAULT TRUE,
    max_bitrate_bps BIGINT,
    pin_hash TEXT,
    preferences JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX user_profiles_user_name_idx ON user_profiles (user_id, LOWER(name));

-- The profile a refresh-token family is acting as (NULL = the account's unrestricted main profile).
ALTER TABLE sessions ADD COLUMN active_profile_id UUID REFERENCES user_profiles(id) ON DELETE SET NULL;

-- Admin opt-in feature flags (AcoustID, keyframe hashing, intro detection, loudness analysis...).
ALTER TABLE worker_config ADD COLUMN feature_settings JSONB NOT NULL DEFAULT '{}'::jsonb;

-- ---------------------------------------------------------------------------------------------
-- Watch Together (Watch Party)
-- ---------------------------------------------------------------------------------------------
CREATE TABLE watch_party_rooms (
    id UUID PRIMARY KEY,
    invite_code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    host_user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    host_profile_id UUID REFERENCES user_profiles(id) ON DELETE SET NULL,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    media_file_id UUID REFERENCES media_files(id) ON DELETE SET NULL,
    control_mode TEXT NOT NULL DEFAULT 'host_only' CHECK (control_mode IN ('host_only', 'open')),
    status TEXT NOT NULL DEFAULT 'idle'
        CHECK (status IN ('idle', 'buffering', 'playing', 'paused', 'ended', 'closed')),
    position_ms BIGINT NOT NULL DEFAULT 0,
    playback_rate REAL NOT NULL DEFAULT 1.0,
    state_version BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    closed_at TIMESTAMPTZ
);
CREATE INDEX watch_party_rooms_open_idx ON watch_party_rooms (created_at DESC) WHERE closed_at IS NULL;
CREATE INDEX watch_party_rooms_item_idx ON watch_party_rooms (item_id);

CREATE TABLE watch_party_members (
    room_id UUID NOT NULL REFERENCES watch_party_rooms(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    profile_id UUID REFERENCES user_profiles(id) ON DELETE SET NULL,
    display_name TEXT NOT NULL,
    role TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('host', 'member')),
    joined_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    left_at TIMESTAMPTZ,
    PRIMARY KEY (room_id, user_id)
);
CREATE INDEX watch_party_members_user_idx ON watch_party_members (user_id) WHERE left_at IS NULL;

CREATE TABLE watch_party_events (
    id UUID PRIMARY KEY,
    room_id UUID NOT NULL REFERENCES watch_party_rooms(id) ON DELETE CASCADE,
    user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    event_type TEXT NOT NULL,
    position_ms BIGINT,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX watch_party_events_room_idx ON watch_party_events (room_id, created_at);

-- ---------------------------------------------------------------------------------------------
-- Playlists, Smart Playlists & Collaborators
-- ---------------------------------------------------------------------------------------------
CREATE TABLE playlists (
    id UUID PRIMARY KEY,
    owner_user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT,
    kind TEXT NOT NULL DEFAULT 'manual' CHECK (kind IN ('manual', 'smart')),
    visibility TEXT NOT NULL DEFAULT 'private' CHECK (visibility IN ('private', 'shared', 'public')),
    smart_rules JSONB,
    smart_sort TEXT,
    smart_limit INTEGER,
    cover_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (kind <> 'smart' OR smart_rules IS NOT NULL)
);
CREATE INDEX playlists_owner_idx ON playlists (owner_user_id, updated_at DESC);
CREATE INDEX playlists_public_idx ON playlists (updated_at DESC) WHERE visibility = 'public';

CREATE TABLE playlist_items (
    id UUID PRIMARY KEY,
    playlist_id UUID NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    added_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    added_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX playlist_items_order_idx ON playlist_items (playlist_id, position);
CREATE INDEX playlist_items_item_idx ON playlist_items (item_id);

CREATE TABLE playlist_collaborators (
    playlist_id UUID NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    can_edit BOOLEAN NOT NULL DEFAULT TRUE,
    added_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (playlist_id, user_id)
);
CREATE INDEX playlist_collaborators_user_idx ON playlist_collaborators (user_id);

-- Per-user ratings & favourites (Smart Playlist "rating" rules, star ratings in Listen).
CREATE TABLE user_item_ratings (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    rating SMALLINT CHECK (rating BETWEEN 0 AND 5),
    favorite BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, item_id)
);

-- ---------------------------------------------------------------------------------------------
-- Play / Listen / Read history (stats, smart-playlist play counts, reading goals)
-- ---------------------------------------------------------------------------------------------
CREATE TABLE play_history (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    profile_id UUID REFERENCES user_profiles(id) ON DELETE SET NULL,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    item_kind TEXT NOT NULL,
    context TEXT NOT NULL DEFAULT 'direct',
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    ended_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    played_ms BIGINT NOT NULL DEFAULT 0 CHECK (played_ms >= 0),
    pages_read INTEGER NOT NULL DEFAULT 0 CHECK (pages_read >= 0),
    completed BOOLEAN NOT NULL DEFAULT FALSE
);
CREATE INDEX play_history_user_time_idx ON play_history (user_id, started_at DESC);
CREATE INDEX play_history_item_idx ON play_history (item_id, user_id);

-- ---------------------------------------------------------------------------------------------
-- Loudness analysis (ReplayGain tags or pure-Rust EBU R128 measurement) per source object
-- ---------------------------------------------------------------------------------------------
CREATE TABLE loudness_analysis (
    source_object_id UUID PRIMARY KEY REFERENCES source_objects(id) ON DELETE CASCADE,
    item_id UUID REFERENCES media_items(id) ON DELETE CASCADE,
    method TEXT NOT NULL CHECK (method IN ('tags', 'r128')),
    integrated_lufs REAL,
    loudness_range_lu REAL,
    true_peak_dbtp REAL,
    track_gain_db REAL,
    album_gain_db REAL,
    analyzed_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX loudness_analysis_item_idx ON loudness_analysis (item_id);

-- ---------------------------------------------------------------------------------------------
-- Highlights, Bookmarks & Notes (EPUB CFI ranges, PDF page/rects, audiobook timestamps)
-- ---------------------------------------------------------------------------------------------
CREATE TABLE annotations (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    profile_id UUID REFERENCES user_profiles(id) ON DELETE SET NULL,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('highlight', 'bookmark', 'note')),
    locator_type TEXT NOT NULL CHECK (locator_type IN ('epub_cfi', 'pdf_page', 'audio_time')),
    cfi_range TEXT,
    page_number INTEGER,
    rects JSONB NOT NULL DEFAULT '[]'::jsonb,
    position_ms BIGINT,
    end_position_ms BIGINT,
    chapter_title TEXT,
    selected_text TEXT,
    note_markdown TEXT,
    color TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at TIMESTAMPTZ,
    CHECK (locator_type <> 'epub_cfi' OR cfi_range IS NOT NULL),
    CHECK (locator_type <> 'pdf_page' OR page_number IS NOT NULL),
    CHECK (locator_type <> 'audio_time' OR position_ms IS NOT NULL)
);
CREATE INDEX annotations_user_item_idx ON annotations (user_id, item_id, updated_at DESC);

-- ---------------------------------------------------------------------------------------------
-- Bookshelves & Reading goals
-- ---------------------------------------------------------------------------------------------
CREATE TABLE bookshelves (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX bookshelves_user_name_idx ON bookshelves (user_id, LOWER(name));

CREATE TABLE bookshelf_items (
    bookshelf_id UUID NOT NULL REFERENCES bookshelves(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position INTEGER NOT NULL DEFAULT 0,
    added_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (bookshelf_id, item_id)
);

CREATE TABLE reading_goals (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    metric TEXT NOT NULL CHECK (metric IN ('books', 'pages', 'minutes')),
    period TEXT NOT NULL CHECK (period IN ('day', 'week', 'month', 'year')),
    target INTEGER NOT NULL CHECK (target > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (user_id, metric, period)
);

-- ---------------------------------------------------------------------------------------------
-- Collections / Box Sets (manual + TMDB auto-grouped)
-- ---------------------------------------------------------------------------------------------
CREATE TABLE collections (
    id UUID PRIMARY KEY,
    owner_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    name TEXT NOT NULL,
    overview TEXT,
    kind TEXT NOT NULL DEFAULT 'manual' CHECK (kind IN ('manual', 'tmdb')),
    tmdb_collection_id TEXT,
    poster_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    backdrop_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX collections_tmdb_idx ON collections (tmdb_collection_id) WHERE tmdb_collection_id IS NOT NULL;

CREATE TABLE collection_items (
    collection_id UUID NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position INTEGER NOT NULL DEFAULT 0,
    added_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (collection_id, item_id)
);
CREATE INDEX collection_items_item_idx ON collection_items (item_id);

-- ---------------------------------------------------------------------------------------------
-- Intro / Credits / Recap markers (from chapters, cross-episode fingerprints, or manual edits)
-- ---------------------------------------------------------------------------------------------
CREATE TABLE media_markers (
    id UUID PRIMARY KEY,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    media_file_id UUID REFERENCES media_files(id) ON DELETE CASCADE,
    marker_type TEXT NOT NULL CHECK (marker_type IN ('intro', 'credits', 'recap', 'preview')),
    start_ms BIGINT NOT NULL CHECK (start_ms >= 0),
    end_ms BIGINT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('chapter', 'fingerprint', 'manual')),
    confidence REAL NOT NULL DEFAULT 1.0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (end_ms > start_ms),
    UNIQUE (item_id, marker_type, source)
);
CREATE INDEX media_markers_item_idx ON media_markers (item_id);

-- ---------------------------------------------------------------------------------------------
-- Opt-in fingerprints (AcoustID / Chromaprint, keyframe perceptual hashes, intro chroma prints)
-- and the identification suggestions derived from them for the Pending Identify modal.
-- ---------------------------------------------------------------------------------------------
CREATE TABLE media_fingerprints (
    id UUID PRIMARY KEY,
    source_object_id UUID NOT NULL REFERENCES source_objects(id) ON DELETE CASCADE,
    fingerprint_kind TEXT NOT NULL
        CHECK (fingerprint_kind IN ('chromaprint', 'keyframe_dhash', 'keyframe_phash', 'intro_audio')),
    algorithm_version INTEGER NOT NULL DEFAULT 1,
    duration_ms BIGINT,
    frame_count INTEGER,
    data BYTEA NOT NULL,
    encoded TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (source_object_id, fingerprint_kind, algorithm_version)
);
CREATE INDEX media_fingerprints_kind_idx ON media_fingerprints (fingerprint_kind);

CREATE TABLE identify_suggestions (
    id UUID PRIMARY KEY,
    source_object_id UUID NOT NULL REFERENCES source_objects(id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    item_kind TEXT NOT NULL,
    title TEXT NOT NULL,
    year INTEGER,
    confidence REAL NOT NULL,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (source_object_id, provider, external_id)
);
CREATE INDEX identify_suggestions_object_idx ON identify_suggestions (source_object_id, confidence DESC);
