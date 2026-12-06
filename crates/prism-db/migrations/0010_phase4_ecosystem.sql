-- Prism Phase 4 (Part A): TV sign-in codes, offline auto-sync rules, cast links, metrics and comics.

-- TV and other keyboard-less devices sign in with a short code approved from a signed-in device
-- (RFC 8628-style device authorization). Only hashes of the codes are stored.
CREATE TABLE device_codes (
    id UUID PRIMARY KEY,
    device_code_hash BYTEA NOT NULL UNIQUE,
    user_code TEXT NOT NULL UNIQUE,
    device_id TEXT NOT NULL,
    device_name TEXT NOT NULL,
    platform TEXT NOT NULL,
    client_ip TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ NOT NULL,
    approved_by UUID REFERENCES users(id) ON DELETE CASCADE,
    approved_profile_id UUID REFERENCES user_profiles(id) ON DELETE SET NULL,
    approved_at TIMESTAMPTZ,
    denied_at TIMESTAMPTZ,
    consumed_at TIMESTAMPTZ,
    last_polled_at TIMESTAMPTZ
);
CREATE INDEX device_codes_expires_idx ON device_codes (expires_at);
CREATE INDEX device_codes_ip_created_idx ON device_codes (client_ip, created_at);

-- Offline auto-sync: per user, profile and device, what to keep downloaded.
CREATE TABLE offline_devices (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    profile_id UUID REFERENCES user_profiles(id) ON DELETE CASCADE,
    device_name TEXT NOT NULL DEFAULT '',
    platform TEXT NOT NULL DEFAULT 'web',
    budget_bytes BIGINT,
    reported_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, device_id)
);

CREATE TABLE offline_rules (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL,
    device_id TEXT NOT NULL,
    -- next_episodes | audiobook_in_progress | playlist | podcast_latest | bookshelf
    kind TEXT NOT NULL,
    target_id UUID,
    item_count INTEGER NOT NULL DEFAULT 3,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    position INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    FOREIGN KEY (user_id, device_id) REFERENCES offline_devices(user_id, device_id) ON DELETE CASCADE
);
CREATE INDEX offline_rules_device_idx ON offline_rules (user_id, device_id, position);

-- What a device reports it holds, so the UI can show what's synced and the space it uses.
CREATE TABLE offline_device_files (
    user_id UUID NOT NULL,
    device_id TEXT NOT NULL,
    media_file_id UUID NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    bytes BIGINT NOT NULL DEFAULT 0,
    synced_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, device_id, media_file_id),
    FOREIGN KEY (user_id, device_id) REFERENCES offline_devices(user_id, device_id) ON DELETE CASCADE
);

-- Casting: Chromecast and AirPlay receivers can't send a bearer token, so a cast plays a
-- short-lived signed URL scoped to one file. Signing out the session revokes its links.
CREATE TABLE cast_links (
    id UUID PRIMARY KEY,
    token_hash BYTEA NOT NULL UNIQUE,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    session_id UUID REFERENCES sessions(id) ON DELETE CASCADE,
    profile_id UUID REFERENCES user_profiles(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    media_file_id UUID NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    receiver TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX cast_links_user_idx ON cast_links (user_id, created_at DESC);

-- Prometheus /metrics: enabled when a scrape token is set (only its hash is kept).
ALTER TABLE worker_config ADD COLUMN metrics_token_hash BYTEA;

-- Comics (CBZ / CBR / CB7) are ebooks with pages.
ALTER TABLE ebook_details
    ADD COLUMN archive_format TEXT,
    ADD COLUMN reading_direction TEXT,
    ADD COLUMN comic_pages JSONB;
