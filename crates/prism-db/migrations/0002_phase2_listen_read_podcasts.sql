-- Prism Phase 2 PostgreSQL Schema: Music, Audiobooks, Owned Podcasts (Video & Audio), and Ebooks (EPUB & PDF)

CREATE TABLE music_album_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    artist_name TEXT NOT NULL,
    release_type TEXT,
    label TEXT,
    musicbrainz_release_id TEXT,
    total_tracks INTEGER,
    total_discs INTEGER
);

CREATE TABLE music_track_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    artist_name TEXT,
    album_artist TEXT,
    album_name TEXT,
    track_number INTEGER,
    disc_number INTEGER,
    replaygain_track_db REAL,
    replaygain_album_db REAL,
    lyrics_text TEXT,
    lyrics_lrc TEXT,
    sample_rate INTEGER,
    bit_depth INTEGER,
    channels INTEGER
);
CREATE INDEX music_track_order_idx ON music_track_details (disc_number, track_number);

CREATE TABLE audiobook_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    author TEXT,
    narrator TEXT,
    series_name TEXT,
    series_index REAL,
    publisher TEXT,
    isbn TEXT,
    asin TEXT,
    abridged BOOLEAN NOT NULL DEFAULT FALSE,
    total_chapters INTEGER NOT NULL DEFAULT 0,
    default_playback_rate REAL NOT NULL DEFAULT 1.0
);

-- Unified chapter timeline supporting both single-file (M4B/chaptered MP3) and multi-file folder audiobooks/podcasts.
CREATE TABLE media_chapters (
    id UUID PRIMARY KEY,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    media_file_id UUID REFERENCES media_files(id) ON DELETE CASCADE,
    chapter_index INTEGER NOT NULL,
    title TEXT NOT NULL,
    start_ms BIGINT NOT NULL,
    end_ms BIGINT NOT NULL,
    file_offset_ms BIGINT NOT NULL DEFAULT 0,
    UNIQUE (item_id, chapter_index)
);
CREATE INDEX media_chapters_item_idx ON media_chapters (item_id, chapter_index);

CREATE TABLE podcast_show_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    author TEXT,
    category TEXT,
    is_video_podcast BOOLEAN NOT NULL DEFAULT FALSE,
    language TEXT
);

CREATE TABLE podcast_episode_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    show_name TEXT,
    episode_number INTEGER,
    season_number INTEGER,
    published_at TEXT,
    is_video BOOLEAN NOT NULL DEFAULT FALSE,
    show_notes TEXT
);
CREATE INDEX podcast_episode_num_idx ON podcast_episode_details (season_number, episode_number);

CREATE TABLE ebook_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    format TEXT NOT NULL,
    author TEXT,
    series_name TEXT,
    series_index REAL,
    publisher TEXT,
    isbn TEXT,
    language TEXT,
    page_count INTEGER,
    spine_count INTEGER,
    has_drm BOOLEAN NOT NULL DEFAULT FALSE,
    toc JSONB NOT NULL DEFAULT '[]'::jsonb
);
CREATE INDEX ebook_details_format_idx ON ebook_details (format);

-- Speed up Listen / Read home tab queries and Continue Listening / Currently Reading shelves
CREATE INDEX IF NOT EXISTS media_items_tab_added_idx ON media_items (client_tab, added_at DESC);
CREATE INDEX IF NOT EXISTS playback_progress_user_recent_idx ON playback_progress (user_id, last_played_at DESC);
