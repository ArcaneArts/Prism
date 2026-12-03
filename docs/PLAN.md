# Prism — Full Implementation Plan

> **Status:** Architecture & Implementation Blueprint (Revision 2 — Pre-Implementation)
> **Scope:** Federated, self-hosted media platform replacing Jellyfin/Plex across Movies, TV Shows, Music, Audiobooks, Podcasts (Video & Audio), and Ebooks (EPUB & PDF).

---

## Table of Contents

1. [Vision, Core Principles & Scope](#1-vision-core-principles--scope)
2. [Overall Architecture](#2-overall-architecture)
3. [Repository, Crate & Package Layout](#3-repository-crate--package-layout)
4. [Data Model](#4-data-model)
5. [APIs & Protocols (Clients, Workers, Relays)](#5-apis--protocols-clients-workers-relays)
6. [Authentication, Permissions & Cross-Worker Sharing](#6-authentication-permissions--cross-worker-sharing)
7. [Storage Layer, Encryption, S3 Direct Streaming & Uploads](#7-storage-layer-encryption-s3-direct-streaming--uploads)
8. [Media Handling Per Content Type](#8-media-handling-per-content-type)
9. [Client Applications (Web, Desktop, Mobile)](#9-client-applications-web-desktop-mobile)
10. [Phased Milestones & Done Criteria](#10-phased-milestones--done-criteria)
11. [Testing Strategy](#11-testing-strategy)
12. [Open Questions & Risks](#12-open-questions--risks)

---

## 1. Vision, Core Principles & Scope

Prism is a self-hosted, worker-first media server and multi-platform player/reader ecosystem designed around clean primitives rather than monolithic server assumptions.

### Core Design Principles
1. **Pure-Rust Backend Everywhere:** The worker runtime, management API, storage/encryption engines, federation engine, and optional relay server are all pure Rust — delivering single-binary/clean deployment, predictable resource usage (crucial for an always-on desktop tray daemon), memory safety, and high concurrency.
2. **Libraries = Lists of Sources:** A **Worker** manages multiple **Libraries**; each **Library** aggregates an ordered list of **Sources** (local folders, S3 prefixes, encrypted S3 prefixes, or shared remote-worker sources). Sources are reusable across libraries, and multiple sources or libraries may point at overlapping or identical folders/prefixes without corrupting catalog state.
3. **Non-Destructive, Database-Organized Media:** Prism **never moves, renames, or restructures** files on a connected drive or S3 bucket. You can attach a giant mixed drive containing movies, TV shows, music, audiobooks, podcasts, and ebooks; Prism scans, identifies via metadata/tags/hashes, and links each file path purely in the database. Newly discovered files are **immediately visible and playable by filename** in a **Pending Processing / Uncategorized** section while background enrichment runs.
4. **PostgreSQL-First with Zero-Config Local Default:** All backend SQL targets a single **PostgreSQL** dialect and schema (`JSONB`, `tsvector`, `pg_trgm`). By default, a worker boots with a zero-config local embedded PostgreSQL database stored in its data directory (evaluated against PGLite / managed embedded native Postgres), while allowing power users to point `DATABASE_URL` directly at an external PostgreSQL server with zero schema changes.
5. **S3 Direct Signed Streaming Priority:** Control requests always go through the Worker, but whenever a media file resides in S3 and can be played directly, the Worker prioritizes generating a short-lived **S3 Presigned URL** so the client streams directly from S3/R2/B2/MinIO without bottlenecking worker bandwidth. Local drives, transcodes, and worker-decrypted streams route through the Worker.
6. **Worker-Scoped Identity, Peer Federation & Optional Relay:** Users authenticate directly to a Worker. Direct LAN and public-internet connections work natively with **no relay required**. An optional, simple `prism-relay` project lets workers publish themselves and lets previously linked clients connect through the relay by presenting a cryptographic **linkage key**.
7. **Three Dedicated Client Experiences (`Watch`, `Listen`, `Read`):** Instead of a one-size-fits-all folder grid, every client offers a **Watch** tab (Netflix-style for Movies, TV Shows, and Video Podcasts), a **Listen** tab (music/audio-player style for Music, Audiobooks, and Audio-Only Podcasts), and a **Read** tab (e-reader style for EPUB and PDF), plus a **Pending / Uncategorized** view for newly added or unmatched files.
8. **Direct-to-Source Uploads:** Clients can upload media directly into any writable source — local drive, S3/encrypted S3 bucket, or another computer's drive exposed via a `read_write` cross-worker share — with resumable chunked transfers.

### Initial Non-Goals (Post-v1 Candidates)
- Live TV / IPTV / DVR tuners
- Photo/video gallery & face recognition
- Comic archives (CBZ/CBR) and manga reader (planned extension of Read tab later)
- DRM-encumbered ebook decryption (Adobe ADEPT / Kindle KFX)
- Built-in torrent/usenet acquisition clients

---

## 2. Overall Architecture

### 2.1 High-Level System Topology

```mermaid
flowchart TB
    subgraph Clients["Client Layer (Shared Vite + React + shadcn/ui)"]
        Web["Web Client (Hosted or Worker-Embedded)"]
        Desktop["Desktop App (Tauri v2 + System Tray)"]
        Mobile["Mobile App (Capacitor iOS & Android)"]
    end

    subgraph RelayLayer["Optional Relay (Pure Rust — Not Required)"]
        Relay["prism-relay (Worker Publish + Client Linkage-Key Tunnel)"]
    end

    subgraph ObjectStorage["Direct Object Storage (When S3 Source Is Used)"]
        S3["S3 / R2 / B2 / MinIO (Presigned Direct Stream Priority)"]
    end

    subgraph HomeNode["Worker A (Standalone Server or Desktop Daemon)"]
        WA_API["HTTPS / HTTP2 / WS API (Client, Admin, Peer)"]
        WA_Core["Scanner / Identifier / Transcoder / Jobs"]
        WA_DB[("PostgreSQL (Local Embedded Default or External DB)")]
        WA_Local[("Local FS Sources")]
        WA_API --- WA_Core
        WA_Core --- WA_DB
        WA_Core --- WA_Local
    end

    subgraph PeerNode["Worker B (Friend / Remote PC / NAS)"]
        WB_API["HTTPS / HTTP2 / WS API (Client, Admin, Peer)"]
        WB_Core["Scanner / Identifier / Transcoder / Jobs"]
        WB_DB[("PostgreSQL (Local Embedded Default or External DB)")]
        WB_Local[("Local Drive Sources")]
        WB_API --- WB_Core
        WB_Core --- WB_DB
        WB_Core --- WB_Local
    end

    Web -->|Direct LAN/Internet HTTPS| WA_API
    Desktop -->|Local IPC / Direct HTTPS| WA_API
    Mobile -->|Direct LAN/Internet HTTPS| WA_API

    Web -.->|Optional Relay w/ Linkage Key| Relay
    Mobile -.->|Optional Relay w/ Linkage Key| Relay
    Desktop -.->|Optional Relay w/ Linkage Key| Relay

    WA_API -.->|Optional Outbound Publish| Relay
    WB_API -.->|Optional Outbound Publish| Relay

    WA_Core --- S3
    Web -->|Presigned S3 URL (Direct Stream Priority)| S3
    Desktop -->|Presigned S3 URL (Direct Stream Priority)| S3
    Mobile -->|Presigned S3 URL (Direct Stream Priority)| S3

    WA_API <-->|Peer Federation: Ed25519 Signed (Direct or via Relay)| WB_API
```

### 2.2 Core Components

| Component | Runtime / Packaging | Role |
|---|---|---|
| **Prism Worker (`prism-worker`)** | Standalone Rust binary (Linux/macOS/Windows, Docker, systemd) **or** supervised sidecar daemon inside the Desktop App | Owns local/external PostgreSQL catalog, authentication, libraries, sources, fast discovery + background identification (using admin-provided TMDB key, MusicBrainz, OpenLibrary, file/media hashes), transcoding/streaming, S3 presigned URL issuance, upload sessions, podcast polling, and peer federation. |
| **Prism Relay (`prism-relay`)** | Optional standalone Rust binary (simple, self-hostable) | Seamless optional NAT traversal. Workers publish their presence to a relay; previously linked clients present a cryptographic **linkage key** proving prior association with that worker, and the relay carries their end-to-end encrypted traffic through. Never required when direct LAN/public connectivity exists. |
| **Prism Web Client** | Vite + React + TypeScript + shadcn/ui static bundle | Served directly from any Worker (embedded via `rust-embed`) or hosted statically. Delivers Watch, Listen, Read, Pending/Uncategorized, Upload Manager, and Admin UI. |
| **Prism Desktop App** | Tauri v2 wrapping the shared web bundle + Rust host | Native desktop player/reader (WebView + worker transcoding in v1) **plus** optional start-with-system background daemon & system tray controller hosting a local `prism-worker`. Closing the UI window keeps the background worker running. |
| **Prism Mobile App** | Capacitor wrapping the shared web bundle + iOS/Android native plugins | Mobile player/reader with native background audio, lock-screen controls, native HLS/AVPlayer/ExoPlayer video, offline downloads, and background chunked uploads. |

### 2.3 Request & Data Path Priority

1. **Control & Catalog Requests:** Always go from Client -> Worker (via Direct LAN/mDNS, Direct Public HTTPS, or optional `prism-relay` with client linkage key).
2. **Media Streaming Priority:**
   - **Priority 1 — Direct S3 Presigned URL:** If the target file lives on an S3 source and does not require server-side transcoding (or server-side decryption), the Worker issues a short-lived S3 Presigned `GET` URL and the client streams directly from S3 with zero worker egress.
   - **Priority 2 — Worker Direct Stream / Decrypt / Transcode:** For local disk sources, encrypted S3 streams decrypted by the worker, remuxes, or video/audio transcodes, the Worker streams bytes or HLS fMP4 segments directly to the client.
3. **Cross-Worker Data Access (Worker B -> Worker A):**
   - **Proxied Mode (Guaranteed):** Client talks to Worker B; Worker B reads/transcodes/writes against Worker A over the authenticated peer connection (direct or via relay).
   - **Delegated Direct Mode (Optimization):** When applicable (e.g., S3 presigned URL or reachable peer), Worker B can forward a scoped transfer URL/ticket from Worker A to avoid double-hop bandwidth.

---

## 3. Repository, Crate & Package Layout

Single monorepo combining a Cargo workspace (pure-Rust backend + Tauri host) and a pnpm workspace (shared UI, player/reader engines, web, desktop, mobile).

```text
Prism/
├── Cargo.toml                        # Rust workspace manifest
├── Cargo.lock
├── package.json                      # pnpm workspace root scripts
├── pnpm-workspace.yaml
├── docs/
│   ├── PLAN.md                       # This architecture & implementation plan
│   ├── PROTOCOL.md                   # Wire specs (generated/maintained alongside prism-protocol)
│   └── CRYPTO.md                     # PrismCrypt v1, Relay Linkage & Federation security spec
│
├── crates/
│   ├── prism-core/                   # Domain IDs, models, config types, error enums, content types
│   ├── prism-crypto/                 # Ed25519 worker identity, relay linkage keys, capability tokens,
│   │                                 # Argon2id, PrismCrypt v1 chunked AEAD, AES-SIV paths, keyring
│   ├── prism-storage/                # StorageDriver trait + LocalFs, S3 (w/ presigned GET/PUT URLs),
│   │                                 # Encrypted<D>, RemoteWorker, path jail, multipart staging
│   ├── prism-db/                     # sqlx PostgreSQL pool, migrations, embedded local Postgres
│   │                                 # runtime bootstrapper, tsvector/pg_trgm search, repositories
│   ├── prism-protocol/               # REST/WS/Peer/Relay DTOs, utoipa OpenAPI generator, events
│   ├── prism-media/                  # Fast discovery scanner, content-type classifier, filename/tag
│   │                                 # parsers (lofty, symphonia, epub, pdf), ffprobe, hash/fingerprint
│   │                                 # matching, metadata providers (admin TMDB, MusicBrainz,
│   │                                 # OpenLibrary, RSS/Podcast 2.0, NFO/OPF), artwork & trickplay
│   ├── prism-transcode/              # FFmpeg runner, HW accel probing (VideoToolbox/NVENC/VAAPI/
│   │                                 # QSV/AMF), DirectPlay/S3Presign/Remux/Transcode decision engine,
│   │                                 # HLS fMP4 segmenter, session lifecycle & disk cache eviction
│   ├── prism-federation/             # Peer trust store, invite exchange, Ed25519 request signing,
│   │                                 # share grant policy engine, catalog delta sync, ticket broker
│   ├── prism-worker-lib/             # Composable Axum server (Client, Admin, Peer APIs), auth,
│   │                                 # upload manager, job scheduler, optional relay publisher,
│   │                                 # embedded web UI
│   ├── prism-worker/                 # Standalone worker CLI binary (config, daemonize, bootstrap)
│   ├── prism-relay/                  # Optional standalone pure-Rust relay (worker publish +
│   │                                 # linkage-key auth + zero-knowledge tunnel forwarding)
│   └── prism-cli/                    # Ops/admin CLI (key backup, offline scan, DB inspect, bench)
│
├── packages/
│   ├── api-client/                   # Auto-generated TS types from prism-protocol OpenAPI +
│   │                                 # typed HTTP/WS client, auth refresh, chunked uploader
│   ├── ui/                           # Shared shadcn/ui components, Tailwind theme tokens,
│   │                                 # Watch (Netflix), Listen (Audio), Read (E-Reader) layouts,
│   │                                 # Pending/Uncategorized browser, Admin & Upload panels
│   └── player/                       # Media & reader engines + PlatformAdapter interface:
│                                     # - video/ (hls.js, libass WASM, trickplay, track picker)
│                                     # - audio/ (gapless music, audiobook chapters/speed, podcast)
│                                     # - reader/ (foliate-js EPUB, pdf.js ranged PDF, annotations)
│
├── apps/
│   ├── web/                          # Shared Vite + React + TanStack Router/Query web app
│   │                                 # (served standalone, embedded in worker, & bundled in apps)
│   ├── desktop/                      # Tauri v2 desktop app
│   │   ├── src-tauri/                # Tauri Rust host: tray icon, autostart, sidecar/daemon
│   │   │                             # supervisor for prism-worker, OS media controls, IPC
│   │   └── tauri.conf.json
│   └── mobile/                       # Capacitor wrapper (iOS & Android)
│       ├── capacitor.config.ts
│       ├── ios/
│       ├── android/
│       └── plugins/                  # Native bridges (background audio, ExoPlayer/AVPlayer,
│                                     # background chunked upload, offline vault, keystore)
│
├── tests/
│   ├── fixtures/                     # Synthetic media test generators (video, audio, epub, pdf)
│   └── integration/                  # Multi-worker federation, S3/MinIO, relay E2E test suites
└── deploy/
    ├── docker/                       # Dockerfile (worker + ffmpeg, relay) & docker-compose.yml
    └── systemd/                      # Service units for standalone worker & relay
```

### Schema & Type Synchronization Pipeline
`prism-protocol` annotates all Client & Admin API DTOs with `utoipa`. A build/CI step emits `openapi.json`, and `openapi-typescript` generates `packages/api-client/src/generated.ts`, keeping the pure-Rust backend and TypeScript apps strictly synchronized.

---

## 4. Data Model

### 4.1 Database Engine Strategy (PostgreSQL-First + Embedded Local Default)
- **Single SQL Dialect (PostgreSQL):** All migrations and queries in `prism-db` target PostgreSQL (`sqlx::PgPool`), leveraging `UUID`, `TIMESTAMPTZ`, `JSONB`, `tsvector` + `GIN` indexes for full-text search, `pg_trgm` for fuzzy title matching, and lock-free MVCC concurrency during heavy background scans.
- **Zero-Config Local Default vs. External PostgreSQL:**
  - If `DATABASE_URL` is configured, `prism-worker` connects directly to the user's external PostgreSQL instance.
  - If `DATABASE_URL` is unset (the default for standalone single-node setups and the desktop tray daemon), `prism-worker` automatically boots a private **local embedded PostgreSQL runtime** storing data inside `<worker_data_dir>/pgdata` (bound exclusively to a local Unix socket / loopback port).
  - *Implementation Note (see Section 12.2 Q1):* Because PGLite is built around Emscripten/JS WASM single-connection execution, the recommended pure-Rust path for true Postgres parity and concurrent background workers is a managed local native PostgreSQL runtime (e.g., `postgresql_embedded` / bundled Postgres binaries) — giving identical external-Postgres compatibility while remaining 100% zero-config.

### 4.2 Core Modeling Invariants: Non-Destructive Paths, Shared Sources & Immediate Visibility

1. **Physical Storage Layer (`storage_connections`, `encryption_profiles`, `sources`, `source_objects`):** Tracks physical locations and discovered file paths keyed by `(source_id, relative_path)` — **files are never moved or renamed**.
2. **Processing State Machine:** Every `source_object` starts as `discovered` immediately upon directory/prefix listing, making it **instantly visible and playable by filename** in the **Pending Processing / Uncategorized** UI before slow probing, hashing, or TMDB/MusicBrainz lookups finish.
3. **Logical Catalog Layer (`libraries`, `library_sources`, `media_items`, extension tables, `media_files`):** Organizes discovered files into Movies, TV Shows, Music, Audiobooks, Podcasts, and Ebooks purely in the database. Multiple libraries can share a source (or point at the exact same folder/prefix), and a single giant mixed drive can feed all 6 content types cleanly!
4. **Deduplicated Artifact Cache (`content_artifacts`):** Keyed by content fingerprint (`blake3` sample/full hash + size) so `ffprobe` data, posters, waveforms, and trickplay sprites are never recomputed across overlapping sources/libraries.

### 4.3 Entity Relationship Overview

```mermaid
erDiagram
    WORKER_CONFIG ||--o{ USERS : authenticates
    WORKER_CONFIG ||--o{ RELAY_LINKAGE_KEYS : issues
    WORKER_CONFIG ||--o{ STORAGE_CONNECTIONS : configures
    WORKER_CONFIG ||--o{ ENCRYPTION_PROFILES : wraps
    WORKER_CONFIG ||--o{ SOURCES : owns
    WORKER_CONFIG ||--o{ LIBRARIES : manages
    WORKER_CONFIG ||--o{ PEER_WORKERS : trusts

    STORAGE_CONNECTIONS ||--o{ SOURCES : backs
    ENCRYPTION_PROFILES ||--o{ SOURCES : encrypts
    PEER_WORKERS ||--o{ SHARE_GRANTS_OUT : receives
    PEER_WORKERS ||--o{ SHARE_GRANTS_IN : grants
    SHARE_GRANTS_IN ||--o{ SOURCES : exposes_remote_source

    LIBRARIES }o--o{ SOURCES : attaches_via_library_sources
    SOURCES ||--o{ SOURCE_OBJECTS : indexes
    LIBRARIES ||--o{ MEDIA_ITEMS : catalogs
    MEDIA_ITEMS ||--o{ MEDIA_FILES : backed_by
    SOURCE_OBJECTS ||--o{ MEDIA_FILES : maps_to

    USERS ||--o{ USER_LIBRARY_PERMISSIONS : granted
    USERS ||--o{ USER_SOURCE_PERMISSIONS : granted
    LIBRARIES ||--o{ USER_LIBRARY_PERMISSIONS : scopes
    SOURCES ||--o{ USER_SOURCE_PERMISSIONS : scopes

    USERS ||--o{ PLAYBACK_PROGRESS : tracks
    MEDIA_ITEMS ||--o{ PLAYBACK_PROGRESS : tracked_by
    USERS ||--o{ ANNOTATIONS : writes
    MEDIA_ITEMS ||--o{ ANNOTATIONS : annotated_on
```

### 4.4 Relational Schema Specification (PostgreSQL)

Primary keys use **UUIDv7** (`UUID`) for k-sortable, globally unique, federation-safe IDs. Timestamps use `TIMESTAMPTZ`.

#### Worker Identity, Metadata Keys & Relay Config
- **`worker_config`** (singleton row):
  - `worker_id` (`TEXT PK`, multibase Ed25519 public key fingerprint, e.g. `wk_...`)
  - `display_name`, `public_key_ed25519` (`BYTEA`), `encrypted_private_key` (`BYTEA`)
  - `direct_endpoints` (`JSONB` — LAN/public URLs), `relay_configs` (`JSONB` — optional relay URLs + worker publish auth tokens)
  - `provider_secrets_encrypted` (`BYTEA` — worker-admin-provided API keys such as **TMDB API key**, optional TVDB key, wrapped by worker KEK)
  - `transcode_settings` (`JSONB`), `created_at`
- **`relay_linkage_keys`**:
  - `id` (`UUID PK`), `user_id` (`UUID FK`, nullable for peer worker linkage), `peer_worker_id` (`TEXT`, nullable), `device_id`, `key_id` (`TEXT UNIQUE` — published as allowed key hash to `prism-relay`), `key_hash` (`BYTEA` — BLAKE3 hash of the client's linkage secret), `revoked_at`, `created_at`

#### Users, Sessions & Permissions
- **`users`**:
  - `id`, `username` (`CITEXT UNIQUE`), `display_name`, `password_hash` (Argon2id), `role` (`owner` | `admin` | `member` | `guest`), `is_disabled`, `max_bitrate_bps`, `content_rating_limit`, `preferences` (`JSONB`), `created_at`, `updated_at`
- **`sessions`**:
  - `id`, `user_id`, `refresh_token_hash`, `device_id`, `device_name`, `platform` (`web` | `desktop` | `ios` | `android`), `relay_linkage_key_id` (`UUID FK`), `ip_addr`, `expires_at`, `revoked_at`, `last_seen_at`
- **`api_keys`**:
  - `id`, `user_id`, `name`, `key_prefix`, `key_hash`, `scopes` (`JSONB`), `expires_at`, `last_used_at`
- **`user_library_permissions`**:
  - `(user_id, library_id)` PK, `can_read`, `can_write`, `can_delete`, `can_download`, `can_share`
- **`user_source_permissions`** (fine-grained per-source override):
  - `(user_id, source_id)` PK, `can_read`, `can_write`, `can_delete`, `quota_bytes`

#### Storage, Encryption & Sources
- **`storage_connections`** (reusable bucket/credential configs so multiple sources can point to different prefixes of the same bucket):
  - `id`, `name`, `kind` (`local_fs` | `s3`), `endpoint_url`, `region`, `bucket`, `encrypted_credentials_blob` (`BYTEA`), `path_style` (`BOOLEAN`), `presign_public_endpoint_url` (optional CDN/public endpoint for S3 presigned URLs), `created_at`
- **`encryption_profiles`**:
  - `id`, `name`, `cipher_suite` (`xchacha20poly1305_v1` | `aes256gcm_v1`), `chunk_size_bytes` (default `65536`), `filename_mode` (`plaintext` | `aes_siv_segment`), `wrapped_dek_blob` (`BYTEA`), `kek_version`, `created_at`
- **`sources`**:
  - `id`, `name`, `driver_kind` (`local_fs` | `s3` | `remote_worker`), `storage_connection_id`, `encryption_profile_id`, `remote_share_in_id`, `remote_source_id`
  - `root_path_or_prefix` (`TEXT` — normalized POSIX prefix or absolute local path)
  - `canonical_locator` (`TEXT` — advisory deduplication key; NOT unique so multiple sources can intentionally target the exact same prefix/folder)
  - `access_mode` (`read_only` | `read_write`), `prefer_direct_presign` (`BOOLEAN` default `true` for S3), `watch_enabled`, `scan_interval_secs`, `last_scanned_at`, `status` (`online` | `degraded` | `offline`), `last_error`
- **`source_objects`** (physical file inventory — immediately populated on fast scan):
  - `id`, `source_id`, `relative_path` (`UNIQUE(source_id, relative_path)`), `filename` (`TEXT` — displayed immediately before metadata finishes), `size_bytes`, `etag_or_mtime`, `content_fingerprint` (fast BLAKE3 head+mid+tail+size), `media_hashes` (`JSONB` — optional OpenSubtitles hash, AcoustID fingerprint, video keyframe perceptual hash), `mime_type`, `detected_kind` (`video` | `audio` | `ebook` | `subtitle` | `artwork` | `sidecar` | `unknown`), `processing_state` (`discovered` | `probing` | `identifying` | `ready` | `uncategorized` | `failed`), `processing_error`, `is_missing`, `discovered_at`, `updated_at`

#### Libraries & Source Attachment
- **`libraries`**:
  - `id`, `name`, `content_type` (`mixed` | `movies` | `tv` | `music` | `audiobooks` | `podcasts` | `ebooks`), `description`, `default_upload_source_id`, `default_upload_subpath` (`TEXT`, optional), `metadata_config` (`JSONB`), `scanner_config` (`JSONB`), `remote_share_in_id` (nullable), `created_at`
  - *Note:* `content_type = mixed` lets a user point a single library at a massive unsorted drive or bucket containing every media type; the worker auto-classifies files and surfaces them in the right client tabs (**Watch**, **Listen**, **Read**)! Typed libraries (`movies`, `music`, etc.) remain available for curated organization.
- **`library_sources`** (core many-to-many join):
  - `(library_id, source_id)` PK, `priority`, `include_globs` (`JSONB`), `exclude_globs` (`JSONB`), `allow_uploads` (`BOOLEAN`), `added_at`

#### Media Items & Content-Type Extensions
- **`media_items`** (unified logical catalog linked to physical paths via `media_files`):
  - `id`, `library_id`, `parent_id` (Episode -> Season -> Series; Track -> Album -> Artist; Podcast Episode -> Show), `item_kind` (`movie` | `series` | `season` | `episode` | `artist` | `album` | `track` | `audiobook` | `podcast_show` | `podcast_episode` | `ebook` | `unclassified_video` | `unclassified_audio` | `unclassified_ebook`)
  - `client_tab` (`watch` | `listen` | `read` | `pending` — derived/indexed for ultra-fast tab queries)
  - `identification_state` (`pending` | `matched` | `uncategorized` | `manual`), `title` (falls back to filename while `pending`/`uncategorized`), `sort_title`, `original_title`, `overview`, `release_date`, `year`, `duration_ms`, `rating_community`, `content_rating`, `external_ids` (`JSONB`), `metadata_locked`, `remote_origin_item_id`, `search_tsv` (`TSVECTOR` generated + GIN indexed), `added_at`, `updated_at`
- **Type-Specific Extension Tables** (1:1 with `media_items.id`):
  - **`movie_details`**: `item_id PK`, `tagline`, `runtime_ms`, `collection_name`, `studio`, `trailer_url`
  - **`series_details`**: `item_id PK`, `status`, `network`, `air_day`
  - **`season_details`**: `item_id PK`, `season_number`
  - **`episode_details`**: `item_id PK`, `season_number`, `episode_number`, `absolute_number`, `intro_start_ms`, `intro_end_ms`, `credits_start_ms`
  - **`artist_details`**: `item_id PK`, `country`, `biography`
  - **`album_details`**: `item_id PK`, `album_type`, `label`, `disc_count`, `track_count`
  - **`track_details`**: `item_id PK`, `disc_number`, `track_number`, `bpm`, `replaygain_track_db`, `replaygain_album_db`, `lyrics_synced`, `lyrics_plain`, `lossless`
  - **`audiobook_details`**: `item_id PK`, `subtitle`, `series_name`, `series_sequence`, `isbn`, `asin`, `publisher`, `language`, `chapters` (`JSONB`)
  - **`podcast_show_details`**: `item_id PK`, `feed_url`, `author`, `language`, `explicit`, `auto_download_policy` (`JSONB`), `retention_count`, `target_source_id`, `last_polled_at`, `feed_etag`, `feed_last_modified`
  - **`podcast_episode_details`**: `item_id PK`, `guid`, `media_kind` (`audio` | `video`), `enclosure_url`, `download_state` (`remote_only` | `downloading` | `downloaded` | `local_only` | `failed`), `published_at`, `episode_number`, `season_number`, `show_notes_html`, `chapters` (`JSONB`), `transcript_url`
  - **`ebook_details`**: `item_id PK`, `format` (`epub` | `pdf`), `epub_version`, `is_fixed_layout`, `has_drm`, `page_count`, `word_count`, `series_name`, `series_sequence`, `isbn`, `publisher`, `language`, `toc` (`JSONB`)
- **Shared Metadata & Physical Linkage Tables:**
  - **`people`** & **`media_credits`** (`actor`, `director`, `writer`, `author`, `narrator`, `host`, `artist`, `album_artist`)
  - **`genres` / `tags`** & **`media_tags`**
  - **`media_files`**: `id`, `item_id`, `source_object_id` (links logical item to exact physical file path without moving it), `role` (`primary` | `version` | `audiobook_part` | `subtitle` | `artwork` | `sidecar`), `version_label`, `part_index`, `container`, `video_codec`, `audio_codec`, `width`, `height`, `hdr_format`, `bitrate_bps`, `sample_rate`, `bit_depth`, `channels`, `language`, `is_default`, `is_forced`, `is_sdh`, `probe_data` (`JSONB`)
  - **`content_artifacts`**: `id`, `content_fingerprint`, `artifact_kind` (`poster` | `backdrop` | `thumb` | `trickplay` | `waveform`), `mime_type`, `width`, `height`, `cache_path`, `size_bytes`, `created_at`

#### User State, Federation, Uploads & Jobs
- **`playback_progress`** (`(user_id, item_id)` PK): `position_ms`, `ebook_locator` (`JSONB`/CFI), `percent_complete`, `playback_rate`, `completed`, `play_count`, `selected_audio_stream`, `selected_subtitle_stream`, `last_played_at`, `updated_at`
- **`annotations`**: `id`, `user_id`, `item_id`, `kind` (`bookmark` | `highlight` | `note`), `locator`, `quote_text`, `note_text`, `color`, `created_at`, `updated_at`
- **`collections` & `collection_items`**
- **`peer_workers`**, **`share_grants_out`**, **`share_grants_in`**
- **`upload_sessions`** (`id`, `user_id`, `target_library_id`, `target_source_id`, `relative_path`, `total_size_bytes`, `received_bytes`, `chunk_size_bytes`, `expected_sha256`, `conflict_policy`, `staging_handle`, `state`, `error_message`, `expires_at`, `created_at`)
- **`jobs`** (PostgreSQL `SELECT ... FOR UPDATE SKIP LOCKED` durable background job queue for fast scans, `ffprobe`, hashing/identification, TMDB/MusicBrainz/OpenLibrary enrichment, trickplay, podcast polling, and peer sync).

---

## 5. APIs & Protocols (Clients, Workers, Relays)

### 5.1 Client-to-Worker API (`/api/v1/*`)

| Domain | Endpoints | Notes |
|---|---|---|
| **Server Info & Auth** | `GET /api/v1/info`<br>`POST /api/v1/auth/login`<br>`POST /api/v1/auth/refresh`<br>`POST /api/v1/auth/logout`<br>`GET /api/v1/auth/me`<br>`POST /api/v1/auth/relay-key` | Login issues access JWT (15 min), rotating refresh token, and (if relay is enabled on the worker) a device-bound **Relay Linkage Key** so the client can later reconnect via `prism-relay` even when away from LAN. |
| **Tab Views & Browsing** | `GET /api/v1/watch/home` (Movies, TV, Video Podcasts)<br>`GET /api/v1/listen/home` (Music, Audiobooks, Audio Podcasts)<br>`GET /api/v1/read/home` (EPUB, PDF)<br>`GET /api/v1/pending` (Pending Processing & Uncategorized files)<br>`GET /api/v1/libraries`<br>`GET /api/v1/libraries/{id}/items`<br>`GET /api/v1/items/{id}`<br>`GET /api/v1/items/{id}/children`<br>`GET /api/v1/search?q=...&tab=...` | Tab endpoints power the Watch (Netflix-style swimlanes), Listen (audio app), and Read (e-reader bookshelf) experiences directly, with optional `?library_id=...` filtering. `/api/v1/pending` lists newly discovered/unmatched files immediately by filename. |
| **Manual Identification** | `GET /api/v1/items/{id}/match-candidates?q=...`<br>`POST /api/v1/items/{id}/identify` | Lets users manually match or re-classify any item in Pending/Uncategorized (or fix a wrong auto-match) without touching the file on disk/S3. |
| **Playback & Streaming (S3 Presign Priority)** | `POST /api/v1/playback/session`<br>`GET /api/v1/stream/{file_id}` (Byte-Range fallback)<br>`GET /api/v1/transcode/{session_id}/master.m3u8`<br>`GET /api/v1/transcode/{session_id}/{variant}/{seg}.m4s`<br>`DELETE /api/v1/transcode/{session_id}`<br>`GET /api/v1/subtitles/{file_id}`<br>`GET /api/v1/artifacts/{artifact_id}` | `POST /playback/session` evaluates client codecs + storage backend:<br>1. If file is on S3 and direct-playable -> returns **`delivery: "s3_presigned"`** with a short-lived signed S3 `GET` URL (+ `expires_at` + refresh endpoint) so the client streams straight from S3.<br>2. Otherwise -> returns **`delivery: "worker_stream"`** (Range stream) or **`delivery: "worker_hls"`** (remux/transcode). |
| **Ebook Access** | `POST /api/v1/ebooks/{item_id}/session`<br>`GET /api/v1/ebooks/{item_id}/file` (Byte-Range)<br>`GET /api/v1/ebooks/{item_id}/epub/manifest`<br>`GET /api/v1/ebooks/{item_id}/epub/resource/{*path}` | `/ebooks/{id}/session` likewise returns a direct **S3 Presigned URL** when the EPUB/PDF is stored unencrypted on S3 (enabling `pdf.js` ranged reads straight against S3!), falling back to worker byte-range streaming for local or encrypted S3 sources. |
| **Progress & Annotations** | `PUT /api/v1/progress/{item_id}`<br>`POST /api/v1/progress/batch`<br>`GET/POST/PATCH/DELETE /api/v1/items/{id}/annotations`<br>`GET/POST/PATCH/DELETE /api/v1/collections` | Supports cross-device watch/listen/read resume sync and offline batch flush. |
| **Direct & Remote Uploads** | `POST /api/v1/uploads`<br>`HEAD /api/v1/uploads/{id}`<br>`PATCH /api/v1/uploads/{id}`<br>`POST /api/v1/uploads/{id}/complete`<br>`DELETE /api/v1/uploads/{id}` | Resumable chunked uploads to any writable source (local drive, S3, encrypted S3, or remote worker's drive). For unencrypted S3, can issue presigned multipart part URLs for direct client-to-S3 upload. Completed uploads immediately create a `discovered` record so the file shows up in **Pending Processing** within milliseconds! |
| **Podcast Subscriptions** | `POST /api/v1/libraries/{id}/podcasts/subscribe`<br>`POST /api/v1/podcasts/{show_id}/refresh`<br>`POST /api/v1/podcasts/episodes/{ep_id}/download` | Subscribe to RSS/Atom feeds (video & audio), refresh metadata, optionally archive episodes to a writable source. |
| **Real-Time Events (WS)** | `GET /api/v1/ws` | Streams `source.file_discovered`, `item.identified`, `scan.progress`, `upload.progress`, `transcode.status`, `progress.synced`, `peer.status`. |

### 5.2 Management / Admin API (`/api/v1/admin/*`)
- **Provider & System Config:** `GET/PUT /admin/settings/providers` (configure worker admin's **TMDB API key**, optional TVDB/MusicBrainz settings), `GET/PUT /admin/settings/relay`, `GET /admin/system/hwaccel`, `GET /admin/jobs`.
- **Storage & Encryption:** CRUD `/admin/storage-connections`, CRUD `/admin/encryption-profiles`, test S3 CORS & presigned URL reachability.
- **Sources & Libraries:** CRUD `/admin/sources`, `POST /admin/sources/{id}/browse`, `POST /admin/sources/{id}/scan`, CRUD `/admin/libraries`, `PUT /admin/libraries/{id}/sources`.
- **Users & Permissions:** CRUD `/admin/users`, `PUT /admin/users/{id}/permissions`, revoke sessions & relay linkage keys.
- **Federation & Sharing:** `POST /admin/shares/invites`, `GET/DELETE /admin/shares/out`, `POST /admin/shares/accept`, `GET/DELETE /admin/shares/in`.

### 5.3 Worker-to-Worker Federation Protocol (`/peer/v1/*`)
Authenticated via **Ed25519 request signatures** (`X-Prism-Peer-Id`, `X-Prism-Timestamp`, `X-Prism-Nonce`, `X-Prism-Grant`, `X-Prism-Signature`), verified on every request by the owning worker against `peer_workers` + `share_grants_out`:
- `POST /peer/v1/handshake/claim`: Exchanges one-time invite secret to establish mutual trust and activate a share grant.
- `GET /peer/v1/shares/{share_id}/manifest`: Returns shared library/source metadata and permission (`read_only` | `read_write`).
- `GET /peer/v1/shares/{share_id}/catalog/delta?cursor=...`: Incremental catalog sync (metadata, `media_files`, identification status, artifact hashes).
- `GET /peer/v1/shares/{share_id}/sources/{source_id}/objects?prefix=...`: Source file listing.
- `GET /peer/v1/shares/{share_id}/sources/{source_id}/blob/{*path}` (`Range` supported): Streams file bytes from owning worker.
- `POST /peer/v1/shares/{share_id}/sources/{source_id}/uploads` (+ `PATCH` / `complete` / `DELETE`): Proxied resumable upload into owning worker's `read_write` source.
- `POST /peer/v1/shares/{share_id}/tickets`: Issues short-lived scoped direct transfer ticket (or S3 presigned URL if permitted by share policy).

### 5.4 Optional Relay Protocol (`prism-relay`) — Worker Publish + Client Linkage Key

The relay is **completely optional**. Direct LAN and public-internet connections bypass it entirely. When enabled:

```mermaid
sequenceDiagram
    participant C as Previously Linked Client
    participant R as prism-relay (Optional)
    participant W as Worker (Behind NAT/Firewall)

    Note over C,W: Earlier (on LAN, public URL, or initial pairing), C linked with W and received a Relay Linkage Key

    W->>R: Outbound Persistent QUIC/TLS Tunnel: Publish(worker_id, worker_sig)
    W->>R: Sync Allowed Client Key Hashes (BLAKE3(linkage_key_i))
    R-->>W: Published(worker_id, relay_endpoint)

    C->>R: Connect(target: worker_id, key_id, HMAC(linkage_key, challenge_nonce))
    R->>R: Verify client proves possession of an allowed linkage key for worker_id
    R->>W: Open Multiplexed Bi-Directional Stream for verified client
    R-->>W: Carry raw end-to-end encrypted TLS bytes between C and W
    C->>W: End-to-End TLS 1.3 (pinned to W's WorkerId) + Normal /api/v1/* Traffic
    W-->>C: Responses, media streams, or S3 Presigned URLs (relay cannot read plaintext)
```

**Key Properties of this Relay Design:**
1. **Simple & Focused:** `prism-relay` does one thing well — accepts outbound publishes from workers, gates incoming connections using the **client linkage key** proof (so unlinked random traffic cannot even touch or wake the worker), and forwards encrypted streams blindly.
2. **Revocable per Device:** Revoking a session/device on the worker pushes a removal of its `key_id` hash to the relay, immediately cutting off relay access for that device.
3. **Browser Support:** For browser web clients reaching a relayed worker, `prism-relay` supports both an authenticated WebSocket/HTTPS tunnel endpoint (authenticated with the linkage token in a lightweight handshake / HttpOnly relay cookie) and SNI TLS passthrough where DNS wildcards are configured, while native Desktop/Mobile apps & peer Workers use direct QUIC/TLS multiplexing over the relay.

---

## 6. Authentication, Permissions & Cross-Worker Sharing

### 6.1 Worker-Scoped Authentication & Relay Linkage
- **First-Run Bootstrap:** Standalone worker prints a one-time setup token (or uses env vars); Desktop app auto-bootstraps a local owner session so first launch is frictionless.
- **Credentials & Sessions:** Argon2id password hashing; 15-minute Ed25519-signed access JWTs; rotating 256-bit refresh tokens with reuse detection.
- **Relay Linkage Key Issuance:** Whenever a client successfully authenticates with a worker (on LAN, via direct URL, or via an invite/QR code), the worker issues a unique per-device **Relay Linkage Key** stored in the client's secure storage (Keychain / Keystore / local encrypted storage) and publishes its hash to any configured `prism-relay`. When the client later leaves home and direct connection fails, it seamlessly falls back to the relay using that linkage key.

### 6.2 Permission Model
- **Roles:** `owner`, `admin`, `member`, `guest` (with optional bitrate cap & content-rating filter).
- **Per-Library & Per-Source Grants:** `can_read`, `can_write`, `can_delete`, `can_download`, `can_share`, plus optional per-source `quota_bytes`.
- **Authoritative Enforcement:** Every upload/delete checks (1) user permission on the library/source, (2) `source.access_mode == read_write`, and (3) for remote sources, both local `share_grants_in.permission == read_write` and remote owning Worker's `share_grants_out.permission == read_write`.

### 6.3 Cross-Worker Sharing (Plain-Language Flow)
1. **Alice (Worker A)** selects one of her libraries (e.g., "Movies" or her mixed media drive) and generates a **Share Invite** (`read_only` or `read_write`, optional expiration/quota).
2. **Bob (Worker B)** pastes or scans Alice's Share Invite on his worker. Worker B connects to Worker A (directly or through a relay using a peer linkage key), exchanges Ed25519 public keys, and activates the share.
3. **What Bob Sees:** Worker B syncs Alice's database catalog (titles, artwork, file references) without copying the actual media files. Alice's movies/shows/music/books immediately appear in Bob's client under **Watch / Listen / Read** (badged as shared from Alice's worker, and filterable by library).
4. **Streaming & Uploading:** When Bob plays one of Alice's files, Worker B fetches the stream from Worker A (or gets an S3 presigned URL if Alice stores it on S3 and allows direct presigning). If Alice granted `read_write`, Bob can upload new files from his phone/desktop directly onto Alice's drive or S3 bucket!
5. **Instant Revocation & Zero Key Leakage:** Alice never shares her S3 credentials, encryption keys, or admin password with Bob, and revoking the share on Worker A cuts off access immediately.

---

## 7. Storage Layer, Encryption, S3 Direct Streaming & Uploads

### 7.1 Composable `StorageDriver` Trait (`prism-storage`)

```rust
#[async_trait]
pub trait StorageDriver: Send + Sync {
    async fn stat(&self, rel_path: &RelPath) -> Result<ObjectMeta, StorageError>;
    async fn list_prefix(&self, prefix: &RelPath) -> Result<BoxStream<'_, Result<ObjectMeta, StorageError>>, StorageError>;
    async fn read_range(&self, rel_path: &RelPath, range: Range<u64>) -> Result<ByteStream, StorageError>;
    async fn presign_get(&self, rel_path: &RelPath, ttl: Duration, response_headers: PresignHeaders) -> Result<Option<Url>, StorageError>;
    async fn presign_put_part(&self, handle: &UploadHandle, part_index: u32, ttl: Duration) -> Result<Option<Url>, StorageError>;
    async fn begin_upload(&self, rel_path: &RelPath, expected_size: Option<u64>) -> Result<UploadHandle, StorageError>;
    async fn write_upload_part(&self, handle: &UploadHandle, part_index: u32, offset: u64, data: Bytes) -> Result<PartReceipt, StorageError>;
    async fn complete_upload(&self, handle: &UploadHandle, parts: Vec<PartReceipt>) -> Result<ObjectMeta, StorageError>;
    async fn abort_upload(&self, handle: &UploadHandle) -> Result<(), StorageError>;
    async fn delete(&self, rel_path: &RelPath) -> Result<(), StorageError>;
    fn capabilities(&self) -> StorageCapabilities;
}
```

- **`LocalFsDriver`**: Strict root-jailed POSIX/Windows path handling, `notify` watcher, staging + atomic rename for uploads. `presign_get` returns `None` (streams through worker).
- **`S3Driver`**: AWS S3, Cloudflare R2, Backblaze B2, MinIO, Wasabi, Ceph RGW. Implements **SigV4 Presigned `GET` URLs** (`presign_get`) and **Presigned Multipart `UploadPart` URLs** (`presign_put_part`) as first-class capabilities! Supports multiple sources pointing at different prefixes (or the exact same prefix) in a single bucket via shared `storage_connections`.
- **`EncryptedStorageDriver<D: StorageDriver>`**: Composable wrapper adding `PrismCrypt v1` random-access encryption over `S3Driver` (or `LocalFsDriver`). By default `presign_get` returns `None` so the worker decrypts on the fly without exposing keys to clients (optional client-side per-file key direct S3 decryption is tracked in Section 12.2 Q2).
- **`RemoteWorkerDriver`**: Delegates storage ops over authenticated `/peer/v1/*` requests to a federated peer worker.

### 7.2 S3 Direct Presigned Streaming Priority
When a client calls `POST /api/v1/playback/session` (or `POST /api/v1/ebooks/{id}/session`):
1. Worker checks if the chosen `media_file` is Direct-Play compatible with the client's capabilities (no container remux or codec transcode required).
2. If **Direct Play** AND the backing source supports `presign_get` (i.e. unencrypted S3 with `prefer_direct_presign = true`):
   - Worker generates a SigV4 presigned `GET` URL (TTL e.g. 2 hours, renewable seamlessly by the client mid-playback via `POST /api/v1/playback/session/{id}/renew` without interrupting playback!).
   - Sets appropriate `response-content-type` and `response-content-disposition` query params so `<video>`, `<audio>`, and `pdf.js` handle Byte-Range seeking directly against S3.
   - **Result:** 0 bytes of media payload traverse the Worker!
3. If the file is on a **local drive**, on **encrypted S3** (worker-decrypted), or requires **remux/transcode**:
   - Worker streams bytes (or on-demand HLS fMP4 segments) through the Worker endpoint.
4. **S3 CORS Helper:** Admin UI includes a one-click "Test Direct Streaming / CORS" diagnostic and outputs the exact minimal CORS JSON rule for AWS S3 / Cloudflare R2 / Backblaze B2 / MinIO so browser clients (`pdf.js`, `foliate-js`, `hls.js`, Web Audio) can issue ranged `GET`s directly to the bucket.

### 7.3 `PrismCrypt v1` — Random-Access Chunked AEAD Encryption
- **Cipher Suite:** Default **XChaCha20-Poly1305** (`0x01`) or optional **AES-256-GCM** (`0x02`) per `EncryptionProfile`.
- **Per-File Key Derivation:** `file_dek = HKDF-SHA256(ikm = profile_dek, salt = file_salt_32B, info = "prismcrypt-v1-file-key")`.
- **Binary Layout:** 64-byte authenticated header (`PRSMENC1`, version, cipher suite, chunk plaintext size default 65,536 B, flags, 32-byte random `file_salt`, 16-byte header MAC) followed by independently authenticated chunks (`<= 65,536 B` ciphertext + 16 B tag). Empty 0-byte files emit 1 empty final chunk (`is_final=1`, 16 B tag, 80 B total).
- **O(1) Seek & Plaintext Length:** $K = \lceil (S_{enc} - 64) / 65552 \rceil$, $S_{plain} = (S_{enc} - 64) - 16K$; any plaintext range `[start, end)` maps in O(1) to exact chunk indices and a single S3 ranged `GET`.
- **Optional Filename Encryption:** `plaintext` (`.prismenc` suffix) or `aes_siv_segment` (deterministic RFC 5297 AES-256-SIV per path segment preserving prefix listings).
- **Key Management:** Profile DEKs wrapped by Worker KEK (OS Keychain / sealed passphrase keystore / secret file); KEK rotation re-wraps metadata only.

### 7.4 Direct & Remote Resumable Uploads (Non-Destructive Path Linking)
- Clients upload into any writable source via `POST /api/v1/uploads` -> `PATCH` chunks (with BLAKE3 per-chunk checksums & `HEAD` resume) -> `POST .../complete`.
- **No Forced Rearrangement:** Uploads land cleanly at the user-specified `relative_path` (or the library/source's configured default upload subpath) and are **never moved later**; the database links the resulting `source_object` into the right logical catalog entries once identified.
- **Direct-to-S3 Upload Optimization:** For unencrypted S3 sources, the worker can return presigned multipart part URLs so the client pushes chunks directly to S3 and calls `complete` on the worker to finalize and immediately index the object.
- **Remote Worker Uploads:** Uploading from a client on Worker B into a `read_write` source hosted on Worker A streams chunks through Worker B -> Worker A (or via delegated ticket) straight onto Worker A's drive/S3, and immediately emits `source.file_discovered` so the item appears in Pending Processing right away.

---

## 8. Media Handling Per Content Type

### 8.0 Fast Discovery, Immediate Availability & Non-Destructive Identification Pipeline

Because users may connect a massive unsorted drive or S3 bucket containing mixed media types, scanning operates as a **two-speed asynchronous pipeline**:

```mermaid
flowchart LR
    A["1. Fast Walk (Seconds): List local FS / S3 ListObjectsV2"] --> B["2. Immediate Catalog Entry (state = discovered): Visible & playable by filename in Pending Processing"]
    B --> C["3. Background Probe & Hash: lofty / epub / pdf / ffprobe + BLAKE3 / media hashes"]
    C --> D["4. Background Identification: Filename + Tags + Hashes + Admin TMDB / MusicBrainz / OpenLibrary"]
    D -->|Confident Match| E["state = ready: Linked in Watch / Listen / Read (Original file path untouched)"]
    D -->|Ambiguous / No Match| F["state = uncategorized: Playable in Uncategorized w/ 1-click Manual Match UI"]
```

- **Zero File Movement:** Whether a file sits at `/giant-drive/unsorted/Inception.2010.mkv` or `s3://bucket/dump/track04.flac`, Prism keeps the exact path untouched and links it in `media_files` -> `media_items`.
- **Multi-Signal Identification:**
  1. **Embedded Metadata & Sidecars:** ID3/Vorbis/MP4 tags (`lofty`), EPUB OPF, PDF info dict, `.nfo`/`.opf`, embedded chapters.
  2. **Filename & Folder Parsing:** Robust token parser for movie titles/years/editions, `S01E01`/anime/daily TV patterns, multi-file audiobook folders.
  3. **Hash & Fingerprint Matching (for messy/generic filenames):** Fast content fingerprints (`BLAKE3`), **OpenSubtitles 64-bit video hash** (64 KiB head + 64 KiB tail + size — works with 2 tiny range reads even on S3!), **AcoustID / Chromaprint** audio fingerprinting for untagged music, and optional sampled video keyframe perceptual hashing (configurable, off/throttled by default on S3 to avoid egress costs).
  4. **External Metadata Providers (Worker-Side Background Jobs):**
     - **TMDB** using the **worker admin's configured API key** (Movies & TV Shows)
     - **MusicBrainz + Cover Art Archive** (Music)
     - **OpenLibrary / Audnexus / Google Books** (Audiobooks & Ebooks)
     - **RSS / Atom / Podcasting 2.0** (Podcasts)

### 8.1 Movies (`Watch` Tab)
- **Grouping & Sidecars:** Groups multi-version files (e.g., 1080p + 4K HDR) under one logical Movie item regardless of which source each version sits on; links external subtitles (`.srt`, `.vtt`, `.ass`, `.sup`) and local artwork/NFOs.
- **Probing & Artwork:** `ffprobe` stream/HDR/chapter inspection (cached by `content_fingerprint`), WebP posters/backdrops, and trickplay sprite sheets + WebVTT for timeline scrubbing.
- **Playback & Worker Transcoding (`prism-transcode`):**
  1. **S3 Direct Presigned Play** (Priority 1 when on unencrypted S3 and codecs match WebView/native player).
  2. **Worker Direct Play** (HTTP Range stream from local FS or worker-decrypted S3).
  3. **Worker Direct Stream / Remux** (MKV -> HLS fMP4 with `-c copy`, <2% CPU).
  4. **Worker Audio-Only Transcode** (copy video, transcode TrueHD/DTS -> AAC/Opus).
  5. **Worker Full Adaptive Transcode** (HLS fMP4 ladder, HDR->SDR tonemapping, HW accel auto-probed: VideoToolbox, NVENC, QSV, VAAPI, AMF -> software `libx264`/`libsvtav1` fallback).
  - Text subtitles rendered natively; ASS/SSA rendered client-side via `libass`/SubtitlesOctopus WASM to avoid forcing video transcode.

### 8.2 TV Shows (`Watch` Tab)
- **Hierarchy:** `Series -> Season -> Episode` (including Specials, multi-episode files `S01E01-E02`, daily shows, anime absolute numbering). Seamlessly merges episodes of the same show across multiple sources (even unsorted folders or local + S3!).
- **Metadata:** Worker-admin TMDB API key + local `.nfo`.
- **UX Features:** Netflix-style "Up Next" / Continue Watching, auto-play next episode countdown, per-series sticky audio/subtitle language preferences, chapter-based (and later audio-fingerprint) Intro/Credits Skip.

### 8.3 Music (`Listen` Tab)
- **Scanning:** Pure-Rust **`lofty`** + **`symphonia`** for instant tag & stream extraction (FLAC, MP3, M4A/ALAC, Ogg, Opus, WAV, WavPack) with zero `ffprobe` process overhead.
- **Hierarchy & Metadata:** `Album Artist -> Album (multi-disc) -> Track`, embedded + folder artwork, `.lrc` synced lyrics, ReplayGain/EBU R128 loudness, enriched via **MusicBrainz + Cover Art Archive** (plus AcoustID fingerprint fallback for untagged files).
- **Playback:** Gapless playback queue, lossless direct play (via S3 Presigned URL when on S3!), optional mobile bandwidth transcode to Opus/AAC via worker, loudness normalization, synced lyrics sheet, playlists & smart playlists.

### 8.4 Audiobooks (`Listen` Tab)
- **Layouts:** Single-file chaptered (`M4B`, `M4A`, chaptered `MP3`, `Opus`) AND multi-file folder audiobooks merged into a single unified virtual timeline in the database.
- **Metadata:** Embedded tags + `metadata.json`/`.opf` + **OpenLibrary / Audnexus / Google Books**.
- **Playback:** Millisecond-accurate cross-device resume, per-book playback speed memory (`0.75x`–`3.0x`, pitch-preserved), chapter drawer, sleep timer (duration or end-of-chapter), timestamped bookmarks & notes, 15s/30s lock-screen skip controls, offline download.

### 8.5 Podcasts — Video (`Watch` Tab) & Audio-Only (`Listen` Tab)
- **Dual Ingestion:**
  1. **RSS / Atom + Podcasting 2.0 Subscriptions:** Background worker poller (`feed-rs`) supporting `podcast:chapters`, `podcast:transcript`, `podcast:person`, and video/audio enclosures. Supports streaming directly or archiving/auto-downloading episodes into a chosen writable Source with retention policies.
  2. **Source-Backed Podcast Files:** Locally placed or uploaded audio/video episodes linked in the database without moving files.
- **Smart Tab Placement & Cross-Mode Playback:**
  - **Video podcast episodes** surface in the **`Watch`** tab (and can smoothly minimize to background audio when locking a phone or switching tabs!).
  - **Audio-only podcast episodes** surface in the **`Listen`** tab alongside Music and Audiobooks.
  - Shared podcast features: variable playback speed, sanitized show notes with clickable timestamps, chapter navigation, transcripts, episode queue.

### 8.6 Ebooks — EPUB & PDF (`Read` Tab)
- **Scanning (Pure Rust):**
  - **EPUB 2 & 3:** `zip` + `quick-xml` parses OPF metadata, spine, NCX/Nav TOC, extracts covers, and flags DRM (`META-INF/encryption.xml`).
  - **PDF:** `lopdf` (+ optional `pdfium-render` for cover rasterization) extracts metadata, outline, and page count.
- **Metadata:** Embedded OPF/PDF tags + Calibre `.opf` + **OpenLibrary / Google Books**.
- **Reader Engines (`packages/player/reader`):**
  - **EPUB (`foliate-js`):** Reflowable & fixed-layout EPUB2/3, paginated (two-column desktop / single-column mobile) and scroll modes, typography customization (font family, size, line height, margins), themes (Light, Sepia, Dark, OLED Black), TOC, in-book search, CFI progress sync, highlights & notes.
  - **PDF (`pdf.js`):** Progressive HTTP Byte-Range loading (straight from **S3 Presigned URL** when on unencrypted S3, or worker byte-range stream for local/encrypted S3!), fit-width/fit-page/two-page spread, dark/invert mode, outline & thumbnail rail, page + scroll sync, bookmarks & highlights.

---

## 9. Client Applications (Web, Desktop, Mobile)

### 9.1 Shared Frontend Architecture (`apps/web` + `packages/*`)
- **Stack:** Vite, React 19, TypeScript (strict), Tailwind CSS v4, **shadcn/ui** (Radix UI), TanStack Router, TanStack Query, Zustand.
- **Top-Level Navigation & Mode-Tailored Experiences:**

| Tab / View | Content Included | UI Paradigm |
|---|---|---|
| **`Watch`** | Movies, TV Shows, Video Podcasts | **Netflix / Streaming-App Style:** Full-bleed hero spotlight, horizontal carousels (Continue Watching, Up Next, Movies, TV Series, Video Podcasts, Genres, Shared Libraries), rich detail modals with cast/seasons/episodes, full-screen cinema player with trickplay & track selector. |
| **`Listen`** | Music, Audiobooks, Audio-Only Podcasts | **Music / Audio-Player App Style:** Sub-nav (`Home`, `Music`, `Audiobooks`, `Podcasts`, `Playlists`, `Queue`), album/cover grids, sortable track tables, persistent bottom Now Playing bar + expandable player with album art, synced lyrics, audiobook chapters, speed & sleep timer. |
| **`Read`** | EPUB Ebooks, PDF Documents | **E-Reader App Style:** Bookshelf & cover grid (Currently Reading with progress rings, Books, Series, Highlights & Notes), distraction-free full-screen reader with typography/theme popover, TOC sidebar, highlight toolbar, and offline reading. |
| **`Pending / Uncategorized`** | Newly discovered, processing, or unmatched files | **Live Inbox / File Browser:** Shows every discovered file immediately by filename with live processing badges (`Queued`, `Identifying...`, `Needs Match`). Every file is playable/readable immediately even before identification finishes, with a 1-click "Identify / Match" dialog. |
| **Global Utilities** | Search (`Cmd+K`), Upload Manager, Admin & Shares | Instant full-text search across Watch/Listen/Read/Pending; drag-and-drop upload drawer targeting any writable source (local, S3, or remote worker); Library/Source/User/Share/TMDB admin console. |

- **Library & Worker Filtering:** Each of `Watch`, `Listen`, and `Read` defaults to a unified view across all accessible libraries (including shared libraries from peer workers) with a clean pill/dropdown filter to focus on a specific Library or Source.
- **Platform Abstraction (`PlatformAdapter`):** Injected per runtime (`web`, `tauri`, `capacitor`) for secure token + relay linkage key storage, offline caching, native media/audio controls, background uploads, and desktop daemon IPC.

### 9.2 Web Client
- Served directly embedded inside every `prism-worker` (`rust-embed`) OR deployed as a standalone static site/PWA that connects to any user-specified Worker (direct URL or via `prism-relay` with linkage key).

### 9.3 Desktop App (Tauri v2) + System Tray Worker Daemon
- **v1 Playback Strategy:** Uses the Tauri WebView (`packages/player`) paired with S3 direct presigned streaming and worker-side remux/transcoding (`prism-transcode`), keeping v1 crisp and cross-platform without native player FFI complexity. (Pluggable `PlatformAdapter` preserves a clean path for optional native `mpv` later.)
- **Decoupled Start-with-System Worker Daemon:**
  - Bundles `prism-worker` as a managed sidecar/daemon process.
  - Starts silently in the **system tray** at OS login (`tauri-plugin-autostart` with `--tray` — no window focus steal).
  - Closing the desktop UI window destroys the WebView to free RAM while the pure-Rust worker daemon continues serving remote clients, running background TMDB/hash identification jobs, and handling peer federation.
  - **Tray Menu:** Worker status (Online / Scanning / Relay Published + active streams), Open Prism, Pause/Resume Background Jobs, Quick Add Local Folder, Copy Direct/Share Link, Start at Login toggle, Quit.
  - **OS Integration:** Native media keys & Now Playing (`souvlaki`: macOS NowPlaying, Windows SMTC, Linux MPRIS), native directory picker for local sources, drag-and-drop folder uploads, local offline pin.

### 9.4 Mobile App (Capacitor — iOS & Android)
- **Native Plugins:**
  - **Background Audio & Lock-Screen Controls:** `AVAudioSession` (iOS) / `MediaSessionService` (Android) for uninterrupted Music, Audiobooks, and Podcasts (plus 15s/30s seek buttons for audiobooks/podcasts).
  - **Native Video Wrapper:** AVPlayer (iOS) / Media3 ExoPlayer (Android) supporting direct S3 presigned streams, worker HLS transcodes, hardware decode, PiP, AirPlay/Chromecast.
  - **Offline Downloads Vault:** Native filesystem + local offline index with progress sync on reconnect.
  - **Background Uploads:** `URLSession` background tasks (iOS) / `WorkManager` (Android) driving Prism's resumable chunked upload API into local, S3, or remote worker sources.
  - **Secure Storage:** iOS Keychain / Android Keystore for auth tokens and relay linkage keys.

---

## 10. Phased Milestones & Done Criteria

### Milestone 0 — Workspace, PostgreSQL Foundation, Auth & Storage/Crypto (Weeks 1–2)
- **Deliverables:**
  - Cargo workspace + pnpm workspace + OpenAPI (`utoipa`) -> TypeScript codegen pipeline.
  - `prism-db`: PostgreSQL schema & migrations (`sqlx`), `tsvector`/`pg_trgm` search setup, and zero-config local embedded Postgres default + external `DATABASE_URL` support.
  - Worker Ed25519 identity, Argon2id + JWT/refresh-token auth, RBAC middleware, Relay Linkage Key issuance.
  - `prism-storage` + `prism-crypto`: `LocalFsDriver`, `S3Driver` (with SigV4 presigned `GET` & multipart `PUT`), `EncryptedStorageDriver` (`PrismCrypt v1` O(1) seek + optional AES-SIV paths).
- **Done Criteria:**
  - `prism-worker` boots zero-config with its local embedded Postgres DB AND also passes the full test suite pointed at an external Postgres container.
  - Property + integration tests pass across `LocalFs`, `S3` (MinIO, including presigned URL direct range streaming), and `EncryptedStorageDriver`.

### Milestone 1 — Libraries, Sources, Immediate Discovery & Resumable Uploads (Weeks 3–4)
- **Deliverables:**
  - Storage Connection, Encryption Profile, Source, and Library (`mixed` + typed) CRUD APIs & Admin UI.
  - Many-to-many `library_sources` (including multi-prefix S3 buckets and multiple libraries sharing the exact same folder/prefix).
  - Fast directory/prefix discovery scanner + `notify` local FS watcher -> immediate `discovered` visibility in **Pending Processing / Uncategorized** (playable by filename right away, zero file moving!).
  - Resumable chunked uploads (`POST/HEAD/PATCH/complete/DELETE`) for Local FS, S3 (with presigned direct upload), and Encrypted S3 + Web Upload Manager UI.
- **Done Criteria:**
  - Pointing Prism at a mixed folder/bucket containing movies, music, and ebooks makes all files visible and playable by filename in Pending Processing within seconds without moving a single file.
  - Overlapping sources/libraries scan cleanly; 1+ GB resumable upload survives mid-transfer interruption and lands directly in the target source.

### Milestone 2 — `Watch` Tab (Movies & TV Shows) + Worker Transcoder & S3 Direct Streaming (Weeks 5–8)
- **Deliverables:**
  - Admin TMDB API key configuration + background identification pipeline (filename/folder parsing, `ffprobe`, OpenSubtitles hash, TMDB enrichment, `.nfo` support, manual match UI).
  - `prism-transcode`: Playback decision engine prioritizing **S3 Presigned Direct Streaming** -> Worker Direct Play -> Worker Remux -> Worker Audio/Full HLS fMP4 Transcode (HW accel + software fallback).
  - Netflix-style **`Watch` Tab** UI + Web Video Player (`hls.js`, client-side ASS subtitles, trickplay scrubbing, Continue Watching / Up Next, live WS progress sync).
- **Done Criteria:**
  - Unencrypted S3 movies stream directly from S3 via presigned URLs (verified zero media bytes proxied by worker); local/incompatible files smoothly remux/transcode via the worker.
  - A TV series split across a local source and an S3 source merges cleanly into one show in `Watch`; unmatched videos stay playable in Pending/Uncategorized until manually matched.

### Milestone 3 — `Listen` Tab (Music, Audiobooks & Podcasts) + Video Podcasts in `Watch` (Weeks 9–12)
- **Deliverables:**
  - **Music:** Pure-Rust `lofty`/`symphonia` scanner, MusicBrainz + Cover Art Archive + AcoustID fallback, gapless audio player, lossless S3/worker streaming + mobile Opus transcode, playlists, synced lyrics.
  - **Audiobooks:** Single-file (`M4B`/chaptered) & multi-file folder scanner, OpenLibrary/Audnexus metadata, chapter sheet, speed memory, sleep timer, timestamped bookmarks.
  - **Podcasts:** RSS/Atom + Podcasting 2.0 poller + local podcast files; audio-only episodes routed to `Listen`, video episodes routed to `Watch` (with seamless minimize-to-audio).
  - Music/Audio-player style **`Listen` Tab** UI + persistent bottom mini-player across all tabs.
- **Done Criteria:**
  - Music, audiobooks, and podcasts scan, identify, and play seamlessly with persistent mini-player, speed/chapter/bookmark persistence, and video podcasts appearing cleanly in `Watch`.

### Milestone 4 — `Read` Tab (EPUB & PDF E-Reader) (Weeks 13–14)
- **Deliverables:**
  - Pure-Rust EPUB 2/3 & PDF scanner/cover extractor + OpenLibrary/Calibre `.opf` enrichment + DRM detection.
  - S3 Presigned Direct URL + worker byte-range streaming for progressive `pdf.js` loading and `foliate-js` EPUB rendering.
  - E-reader style **`Read` Tab** UI (bookshelf, reading progress rings, themes/typography, TOC, in-book search, synced highlights/bookmarks/notes, CFI/page sync).
- **Done Criteria:**
  - EPUB2/3 and 100+ MB PDFs (including progressive range-loaded PDFs from S3) open rapidly, render cleanly on desktop & mobile viewports, and sync reading progress + highlights across sessions.

### Milestone 5 — Cross-Worker Federation & Remote Source Uploads (Weeks 15–18)
- **Deliverables:**
  - `prism-federation`: Ed25519 peer auth, Share Invite generation & claim handshake, `read_only` vs `read_write` grant enforcement, instant revocation.
  - `RemoteWorkerDriver`, incremental catalog delta sync, cross-worker playback (proxied + delegated direct/S3 presign option), and remote uploads from client -> Worker B -> Worker A's drive/S3.
- **Done Criteria:**
  - Worker A shares a library (`read_only` and `read_write` cases) with Worker B; a client authenticated solely to Worker B browses Alice's media inside `Watch`/`Listen`/`Read`, streams it, and uploads new files directly onto Worker A's local disk; revocation on Worker A immediately blocks access.

### Milestone 6 — Optional `prism-relay` (Worker Publish + Client Linkage Key) (Weeks 19–20)
- **Deliverables:**
  - Standalone pure-Rust `prism-relay`: outbound worker publish tunnel (QUIC + TLS/WSS fallback), client linkage-key challenge-response gate, zero-knowledge E2EE stream forwarding, device revocation sync.
  - Client connection manager: tries LAN/direct first, automatically falls back to `prism-relay` with stored linkage key when direct connection is unreachable.
- **Done Criteria:**
  - Direct LAN/public connections operate with zero relay configured.
  - When a worker publishes to `prism-relay` behind NAT, a previously linked client connects seamlessly via linkage key while an unlinked client is rejected at the relay; packet inspection on the relay confirms zero plaintext exposure.

### Milestone 7 — Desktop App (Tauri + System Tray Daemon) & Mobile App (Capacitor) (Weeks 21–24)
- **Deliverables:**
  - **Desktop (`apps/desktop`):** Tauri v2 app bundling `prism-worker` sidecar daemon, OS autostart (`--tray`), system tray controls, native folder picker, OS media keys/Now Playing, installers (DMG, MSI/NSIS, AppImage/DEB).
  - **Mobile (`apps/mobile`):** Capacitor iOS & Android builds with native background audio/lock-screen controls, native AVPlayer/ExoPlayer video, offline vault, background chunked uploads, Keychain/Keystore auth + linkage key storage.
- **Done Criteria:**
  - Desktop starts silently in system tray at OS login and keeps serving clients after the GUI window closes.
  - iOS and Android apps handle locked-screen audio, video playback, offline EPUB/PDF reading, and background uploads to local, S3, and remote-worker sources.

---

## 11. Testing Strategy

### 11.1 Unit & Property-Based Testing (Rust)
- **`prism-crypto`:** `proptest` round-trip & random byte-range seek tests for `PrismCrypt v1` (0 B, 1 B, chunk boundary ±1, multi-MB), tamper/truncation/reorder rejection, AES-SIV path tests, relay linkage-key challenge-response verification.
- **`prism-storage`:** Shared conformance suite across `LocalFsDriver`, `S3Driver` (including SigV4 presigned GET/PUT tests), `EncryptedStorageDriver<D>`, and `RemoteWorkerDriver`; path-traversal & symlink-escape fuzzing.
- **`prism-media`:** Golden-file tests for mixed-drive classification, Movie/TV/Music/Audiobook/Podcast/EPUB/PDF parsers, OpenSubtitles hash calculation, and immediate `discovered` -> `ready`/`uncategorized` state transitions (asserting zero source files are modified or moved).
- **`prism-federation` & `prism-relay`:** Signature/nonce replay tests, `read_only` write rejection, instant share revocation, unlinked client rejection at relay.

### 11.2 Integration Testing
- **Database Parity Matrix:** Every DB integration suite runs against BOTH the zero-config **local embedded Postgres** runtime AND a standard **PostgreSQL Docker container** to guarantee 100% behavioral parity.
- **Storage & Presign Matrix:** Ephemeral **MinIO** container testing multi-prefix buckets, overlapping libraries, direct client HTTP Range reads via S3 presigned URLs (confirming worker proxy bypass), encrypted S3 streaming, and interrupted resumable uploads.
- **Multi-Worker + Relay Harness:** Spawns Worker A, Worker B, and optional `prism-relay` to test direct connection, relay fallback via linkage key, cross-worker streaming, remote uploads, and revocation end-to-end.

### 11.3 Frontend & E2E Testing
- **TypeScript Unit/Component:** Vitest + React Testing Library for `packages/api-client`, upload queue state machine, and player/reader state stores.
- **Web E2E (Playwright):** Live `prism-worker` seeded with synthetic fixtures (`tests/fixtures/`) validating login, mixed-drive scan -> immediate Pending Processing playback -> identified appearance in `Watch`, `Listen`, and `Read` tabs, manual match UI, drag-and-drop upload, S3 presigned playback, and cross-worker sharing.
- **Desktop & Mobile QA:** Tauri smoke tests for daemon autostart/tray/close-to-tray stream continuity; iOS & Android emulator/device checklist for lock-screen audio, Bluetooth controls, background uploads, and airplane-mode offline reading/playback.

---

## 12. Open Questions & Risks

### 12.1 Technical Risks & Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| **Embedded Postgres Packaging & Footprint** | PGLite is built for JS/Emscripten WASM (single-connection) rather than pure-Rust multi-threaded servers; bundling native Postgres adds ~40–60 MB disk footprint and ~40–60 MB idle RAM on desktop. | Evaluate managed local native Postgres (`postgresql_embedded` / bundled Postgres binaries over Unix socket) vs SQLite-local + Postgres-external (see Q1 below) before Milestone 0 locks in `prism-db`. |
| **S3 CORS & Presigned URL Expiry Mid-Playback** | Browsers reject direct S3 Range reads if bucket CORS isn't configured; long movies (>2h) or paused sessions can outlive a presigned URL's TTL. | Ship built-in CORS validator + copyable CORS policy snippet in Admin UI; implement automatic seamless URL renewal (`POST /playback/session/{id}/renew`) before TTL expiry and graceful worker-proxy fallback if direct S3 fetch fails. |
| **Mixed-Drive Misidentification** | A single huge unsorted drive with ambiguous filenames (e.g., `01.mp3` or `vid.mkv`) can be misclassified between Movies, TV, Podcasts, or Audiobooks. | Never move files; surface everything immediately in **Pending Processing / Uncategorized** playable by filename; require high match confidence before auto-linking; provide fast bulk & single-item "Identify / Reclassify" UI. |
| **Video Frame Hashing Cost on S3** | Computing perceptual video frame hashes requires reading megabytes of video per file, which can be slow and incur S3 egress charges on huge buckets. | Tier identification signals by cost: (1) filename + embedded tags (zero/tiny I/O), (2) OpenSubtitles 64 KiB head+tail hash (128 KiB total), (3) optional audio Chromaprint, (4) video frame hashing strictly opt-in or local-FS-only by default. |
| **FFmpeg Bundling & Licensing (LGPL/GPL)** | Statically linking GPL FFmpeg creates licensing issues; missing FFmpeg breaks transcoding on desktop. | Invoke `ffmpeg`/`ffprobe` as external/sidecar processes; support clean LGPL/hardware-accelerated builds or guided installation on desktop. |
| **iOS/Android Background Execution** | Mobile OSes freeze WebView JS when backgrounded, killing JS audio queues and uploads. | Offload background audio to native `AVAudioSession`/`MediaSessionService` and large uploads to native `URLSession`/`WorkManager` Capacitor plugins. |

### 12.2 Follow-Up Questions to Further Refine the Plan

1. **Embedded Postgres Implementation Choice:** Since PGLite is primarily a JS/Emscripten WASM runtime (single-connection, awkward to embed natively inside a pure-Rust multithreaded server), would you prefer:
   - **(a) Managed Local Native Postgres** (Prism bundles/bootstraps a private local `postgres` binary on a local socket by default, and switches seamlessly to an external `DATABASE_URL` when provided — 100% real Postgres, ~40–60 MB desktop overhead), OR
   - **(b) Research/Use PGLite WASM** specifically inside Rust (smaller binary, but higher engineering risk and single-connection concurrency limits), OR
   - **(c) Dual-driver SQLite (local default) + PostgreSQL (external option)** if keeping desktop tray binary size and idle RAM ultra-small (<30 MB) is higher priority?
2. **Direct S3 Streaming for *Encrypted* S3 Sources:** For **unencrypted** S3, direct S3 presigned URL streaming works out-of-the-box for all clients. For **encrypted** S3 (`PrismCrypt v1`), should we:
   - **(a)** Stream encrypted S3 files through the Worker (so decryption keys never leave the Worker, while unencrypted S3 uses direct presigned URLs), OR
   - **(b)** Also support direct client-to-S3 streaming for encrypted files by handing the authenticated client a presigned S3 URL + that single file's derived `file_dek` (zero worker egress even for encrypted S3, with client-side chunk decryption)?
3. **Cross-Worker Sharing — Who Gets Access on the Receiving Worker?** When Worker A (Alice) shares a library with Worker B (Bob), should:
   - **(a)** All users on Worker B automatically see Alice's shared library, OR
   - **(b)** Only Worker B's admin sees it initially and explicitly grants read / read-write access to specific users on Worker B (matching local library permissions)?
4. **Cross-Worker S3 Presigned URLs:** If Alice's worker has an S3 source and shares that library with Bob's worker, should Bob's client be allowed to receive a **direct S3 presigned URL** (issued by Alice's worker via Bob's worker) for zero-hop streaming, or should cross-worker media always route through the workers/relay so Alice's bucket endpoint isn't exposed to Bob's clients?
5. **Podcast Storage Default:** When a user subscribes to an RSS podcast feed (audio or video), should Prism default to **streaming directly from the podcast feed URL** (tracking progress/queue with zero disk/S3 usage, plus an opt-in "Auto-Download / Archive to Source" toggle per show), or auto-download new episodes into a source by default?
6. **Identification & Fingerprinting Depth:** For poorly named or untagged files on a giant mixed drive, is this tiered approach right for v1:
   - Tier 1 (always on): Filename/folder parsing + embedded tags + `.nfo`/`.opf` + fast OpenSubtitles 64 KiB head/tail hash + admin TMDB / MusicBrainz / OpenLibrary
   - Tier 2 (optional / local-first): Audio fingerprinting (AcoustID/Chromaprint) & video keyframe perceptual hashing (opt-in so it doesn't burn CPU or S3 egress unexpectedly)?
7. **Relay Hosting & Packaging Scope:** For the optional `prism-relay` project, should it be designed purely as a **self-hostable single binary / Docker image** (where a user runs their own tiny VPS relay and plugs its URL into their workers), and should one worker be able to publish to **multiple relays simultaneously** for redundancy?
