-- Prism Phase 1 PostgreSQL Schema

CREATE EXTENSION IF NOT EXISTS pg_trgm;

CREATE TABLE worker_config (
    id SMALLINT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    worker_id TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    public_key_ed25519 BYTEA NOT NULL,
    encrypted_private_key BYTEA NOT NULL,
    direct_endpoints JSONB NOT NULL DEFAULT '[]'::jsonb,
    relay_config JSONB,
    provider_secrets_encrypted BYTEA,
    transcode_settings JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE users (
    id UUID PRIMARY KEY,
    username TEXT NOT NULL,
    display_name TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    is_admin BOOLEAN NOT NULL DEFAULT FALSE,
    is_owner BOOLEAN NOT NULL DEFAULT FALSE,
    is_disabled BOOLEAN NOT NULL DEFAULT FALSE,
    max_bitrate_bps BIGINT,
    content_rating_limit TEXT,
    preferences JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX users_username_lower_idx ON users (LOWER(username));

CREATE TABLE relay_linkage_keys (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    key_id TEXT NOT NULL UNIQUE,
    key_hash BYTEA NOT NULL,
    revoked_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX relay_linkage_keys_user_idx ON relay_linkage_keys (user_id);

CREATE TABLE sessions (
    id UUID PRIMARY KEY,
    family_id UUID NOT NULL,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    refresh_token_hash BYTEA NOT NULL UNIQUE,
    device_id TEXT NOT NULL,
    device_name TEXT NOT NULL,
    platform TEXT NOT NULL,
    relay_linkage_key_id UUID REFERENCES relay_linkage_keys(id) ON DELETE SET NULL,
    ip_addr TEXT,
    expires_at TIMESTAMPTZ NOT NULL,
    rotated_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX sessions_family_idx ON sessions (family_id);
CREATE INDEX sessions_user_idx ON sessions (user_id);

CREATE TABLE api_keys (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    key_prefix TEXT NOT NULL,
    key_hash BYTEA NOT NULL UNIQUE,
    scopes JSONB NOT NULL DEFAULT '[]'::jsonb,
    expires_at TIMESTAMPTZ,
    last_used_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE storage_connections (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 's3',
    endpoint_url TEXT,
    region TEXT NOT NULL,
    bucket TEXT NOT NULL,
    encrypted_credentials_blob BYTEA NOT NULL,
    path_style BOOLEAN NOT NULL DEFAULT TRUE,
    presign_public_endpoint_url TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE sources (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    driver_kind TEXT NOT NULL,
    storage_connection_id UUID REFERENCES storage_connections(id) ON DELETE RESTRICT,
    encrypt_s3 BOOLEAN NOT NULL DEFAULT FALSE,
    s3_filename_mode TEXT NOT NULL DEFAULT 'object_id',
    root_path_or_prefix TEXT NOT NULL,
    canonical_locator TEXT NOT NULL,
    access_mode TEXT NOT NULL DEFAULT 'read_write',
    watch_enabled BOOLEAN NOT NULL DEFAULT TRUE,
    scan_interval_secs INTEGER,
    last_scanned_at TIMESTAMPTZ,
    status TEXT NOT NULL DEFAULT 'online',
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX sources_locator_idx ON sources (canonical_locator);

CREATE TABLE source_objects (
    id UUID PRIMARY KEY,
    source_id UUID NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    relative_path TEXT NOT NULL,
    storage_key TEXT NOT NULL,
    filename TEXT NOT NULL,
    size_bytes BIGINT NOT NULL DEFAULT 0,
    ciphertext_size_bytes BIGINT,
    etag_or_mtime TEXT,
    content_fingerprint TEXT,
    media_hashes JSONB NOT NULL DEFAULT '{}'::jsonb,
    mime_type TEXT,
    detected_kind TEXT NOT NULL DEFAULT 'unknown',
    processing_state TEXT NOT NULL DEFAULT 'discovered',
    processing_error TEXT,
    is_missing BOOLEAN NOT NULL DEFAULT FALSE,
    discovered_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (source_id, relative_path)
);
CREATE INDEX source_objects_state_idx ON source_objects (processing_state, detected_kind);
CREATE INDEX source_objects_fingerprint_idx ON source_objects (content_fingerprint);

CREATE TABLE file_encryption_keys (
    source_object_id UUID PRIMARY KEY REFERENCES source_objects(id) ON DELETE CASCADE,
    cipher_suite TEXT NOT NULL DEFAULT 'aes256gcm_v1',
    chunk_size_bytes INTEGER NOT NULL DEFAULT 65536,
    file_salt BYTEA NOT NULL,
    wrapped_file_key BYTEA NOT NULL,
    kek_version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE libraries (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    content_type TEXT NOT NULL DEFAULT 'mixed',
    description TEXT,
    default_upload_source_id UUID REFERENCES sources(id) ON DELETE SET NULL,
    default_upload_subpath TEXT,
    metadata_config JSONB NOT NULL DEFAULT '{}'::jsonb,
    scanner_config JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE library_sources (
    library_id UUID NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    source_id UUID NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    priority INTEGER NOT NULL DEFAULT 0,
    include_globs JSONB NOT NULL DEFAULT '[]'::jsonb,
    exclude_globs JSONB NOT NULL DEFAULT '[]'::jsonb,
    allow_uploads BOOLEAN NOT NULL DEFAULT TRUE,
    added_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (library_id, source_id)
);
CREATE INDEX library_sources_source_idx ON library_sources (source_id);

CREATE TABLE user_library_permissions (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    library_id UUID NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    access_level TEXT NOT NULL DEFAULT 'read',
    can_delete BOOLEAN NOT NULL DEFAULT FALSE,
    can_download BOOLEAN NOT NULL DEFAULT TRUE,
    PRIMARY KEY (user_id, library_id)
);

CREATE TABLE content_artifacts (
    id UUID PRIMARY KEY,
    content_fingerprint TEXT NOT NULL,
    artifact_kind TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    width INTEGER,
    height INTEGER,
    cache_path TEXT NOT NULL,
    size_bytes BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (content_fingerprint, artifact_kind)
);

CREATE TABLE media_items (
    id UUID PRIMARY KEY,
    library_id UUID NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    parent_id UUID REFERENCES media_items(id) ON DELETE CASCADE,
    item_kind TEXT NOT NULL,
    client_tab TEXT NOT NULL DEFAULT 'pending',
    identification_state TEXT NOT NULL DEFAULT 'pending',
    title TEXT NOT NULL,
    sort_title TEXT NOT NULL,
    original_title TEXT,
    overview TEXT,
    release_date TEXT,
    year INTEGER,
    duration_ms BIGINT,
    rating_community REAL,
    content_rating TEXT,
    external_ids JSONB NOT NULL DEFAULT '{}'::jsonb,
    poster_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    backdrop_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    trickplay_vtt_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    trickplay_sprite_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL,
    metadata_locked BOOLEAN NOT NULL DEFAULT FALSE,
    search_tsv TSVECTOR GENERATED ALWAYS AS (
        setweight(to_tsvector('simple', COALESCE(title, '')), 'A') ||
        setweight(to_tsvector('simple', COALESCE(original_title, '')), 'B') ||
        setweight(to_tsvector('simple', COALESCE(overview, '')), 'C')
    ) STORED,
    added_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX media_items_lib_tab_idx ON media_items (library_id, client_tab, item_kind);
CREATE INDEX media_items_parent_idx ON media_items (parent_id);
CREATE INDEX media_items_search_tsv_idx ON media_items USING GIN (search_tsv);
CREATE INDEX media_items_title_trgm_idx ON media_items USING GIN (title gin_trgm_ops);

CREATE TABLE movie_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    tagline TEXT,
    runtime_ms BIGINT,
    collection_name TEXT,
    studio TEXT,
    trailer_url TEXT
);

CREATE TABLE series_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    status TEXT,
    network TEXT
);

CREATE TABLE season_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    season_number INTEGER NOT NULL
);

CREATE TABLE episode_details (
    item_id UUID PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    season_number INTEGER NOT NULL,
    episode_number INTEGER NOT NULL,
    absolute_number INTEGER,
    intro_start_ms BIGINT,
    intro_end_ms BIGINT,
    credits_start_ms BIGINT
);
CREATE INDEX episode_details_num_idx ON episode_details (season_number, episode_number);

CREATE TABLE people (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    sort_name TEXT NOT NULL,
    external_ids JSONB NOT NULL DEFAULT '{}'::jsonb,
    avatar_artifact_id UUID REFERENCES content_artifacts(id) ON DELETE SET NULL
);
CREATE UNIQUE INDEX people_name_lower_idx ON people (LOWER(name));

CREATE TABLE media_credits (
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    person_id UUID NOT NULL REFERENCES people(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    character_or_note TEXT,
    order_index INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (item_id, person_id, role)
);

CREATE TABLE genres (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL
);
CREATE UNIQUE INDEX genres_name_lower_idx ON genres (LOWER(name));

CREATE TABLE media_tags (
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    genre_id UUID NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, genre_id)
);

CREATE TABLE media_files (
    id UUID PRIMARY KEY,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    source_object_id UUID NOT NULL REFERENCES source_objects(id) ON DELETE CASCADE,
    role TEXT NOT NULL DEFAULT 'primary',
    version_label TEXT,
    part_index INTEGER,
    container TEXT,
    video_codec TEXT,
    audio_codec TEXT,
    width INTEGER,
    height INTEGER,
    hdr_format TEXT,
    bitrate_bps BIGINT,
    sample_rate INTEGER,
    bit_depth INTEGER,
    channels INTEGER,
    language TEXT,
    is_default BOOLEAN NOT NULL DEFAULT FALSE,
    is_forced BOOLEAN NOT NULL DEFAULT FALSE,
    is_sdh BOOLEAN NOT NULL DEFAULT FALSE,
    probe_data JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (item_id, source_object_id)
);
CREATE INDEX media_files_object_idx ON media_files (source_object_id);

CREATE TABLE playback_progress (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position_ms BIGINT NOT NULL DEFAULT 0,
    ebook_locator JSONB,
    percent_complete REAL NOT NULL DEFAULT 0.0,
    playback_rate REAL NOT NULL DEFAULT 1.0,
    completed BOOLEAN NOT NULL DEFAULT FALSE,
    play_count INTEGER NOT NULL DEFAULT 0,
    selected_audio_stream INTEGER,
    selected_subtitle_stream INTEGER,
    last_played_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, item_id)
);

CREATE TABLE import_batches (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target_library_id UUID REFERENCES libraries(id) ON DELETE SET NULL,
    target_source_id UUID NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    state TEXT NOT NULL DEFAULT 'staging',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE import_entries (
    id UUID PRIMARY KEY,
    batch_id UUID NOT NULL REFERENCES import_batches(id) ON DELETE CASCADE,
    filename TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    size_bytes BIGINT NOT NULL,
    identification_state TEXT NOT NULL DEFAULT 'pending',
    matched_metadata JSONB,
    upload_session_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE upload_sessions (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target_library_id UUID REFERENCES libraries(id) ON DELETE SET NULL,
    target_source_id UUID NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    relative_path TEXT NOT NULL,
    storage_key TEXT NOT NULL,
    plaintext_size_bytes BIGINT NOT NULL,
    ciphertext_size_bytes BIGINT,
    received_bytes BIGINT NOT NULL DEFAULT 0,
    chunk_size_bytes INTEGER NOT NULL DEFAULT 4194304,
    conflict_policy TEXT NOT NULL DEFAULT 'rename',
    staging_handle TEXT,
    pre_identified_metadata JSONB,
    wrapped_file_key BYTEA,
    file_salt BYTEA,
    encryption_chunk_size INTEGER,
    state TEXT NOT NULL DEFAULT 'pending',
    error_message TEXT,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX upload_sessions_state_idx ON upload_sessions (state, expires_at);

CREATE TABLE jobs (
    id UUID PRIMARY KEY,
    job_type TEXT NOT NULL,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    state TEXT NOT NULL DEFAULT 'queued',
    progress_pct REAL NOT NULL DEFAULT 0.0,
    attempts INTEGER NOT NULL DEFAULT 0,
    run_after TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    started_at TIMESTAMPTZ,
    finished_at TIMESTAMPTZ,
    error_message TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX jobs_poll_idx ON jobs (state, run_after, created_at);
