# Prism — Full Implementation Plan

> **Status:** Architecture & Implementation Blueprint (Revision 3 — Pre-Implementation)
> **Scope:** Self-hosted media ownership platform replacing Jellyfin/Plex across Movies, TV Shows, Music, Audiobooks, Podcasts (Video & Audio), and Ebooks (EPUB & PDF).

---

## Table of Contents

1. [Vision, Core Principles & Scope](#1-vision-core-principles--scope)
2. [Overall Architecture](#2-overall-architecture)
3. [Repository, Crate & Package Layout](#3-repository-crate--package-layout)
4. [Data Model](#4-data-model)
5. [APIs & Protocols (Clients, Workers, Relay)](#5-apis--protocols-clients-workers-relay)
6. [Authentication, Users & Permissions](#6-authentication-users--permissions)
7. [Storage Layer, S3 Encryption, Direct Streaming & Ingestion](#7-storage-layer-s3-encryption-direct-streaming--ingestion)
8. [Media Handling Per Content Type](#8-media-handling-per-content-type)
9. [Client Applications (Web, Desktop, Mobile)](#9-client-applications-web-desktop-mobile)
10. [Phased Development Roadmap & Done Criteria](#10-phased-development-roadmap--done-criteria)
11. [Testing Strategy](#11-testing-strategy)
12. [Risks & Mitigations](#12-risks--mitigations)

---

## 1. Vision, Core Principles & Scope

Prism is a self-hosted, pure-Rust media server and multi-platform client ecosystem built for **true media ownership** — protecting your movies, TV shows, music, audiobooks, podcasts, and ebooks from streaming removals, licensing disappearances, and cloud-provider scanning.

### Core Design Principles
1. **Pure-Rust Backend Everywhere:** The worker server, management API, storage/encryption engines, and optional 1:1 relay are all pure Rust — delivering fast, memory-safe, low-overhead execution across standalone servers, Docker containers, and the desktop system-tray daemon.
2. **Libraries = Lists of Sources:** A **Worker** manages multiple **Libraries**; each **Library** lists multiple **Sources** (raw local folders or S3/encrypted S3 bucket prefixes). Sources can be shared across libraries, two sources can point at different prefixes in the same S3 bucket, and two libraries can even point at the exact same folder or prefix without colliding.
3. **Real PostgreSQL Everywhere (Embedded Subprocess Default):** `prism-worker` speaks 100% real PostgreSQL (`UUIDv7`, `JSONB`, `tsvector` + `GIN`, `pg_trgm`, MVCC). By default it launches and manages a private embedded **PostgreSQL subprocess** stored inside its local data directory (zero manual DB setup), while allowing any deployment to point `DATABASE_URL` at an external PostgreSQL server seamlessly.
4. **S3 Anti-Scanning Encryption + Direct Client Streaming:** Local drives stay raw and unencrypted. Cloud **S3 sources** use per-file random-access encryption (`PrismCrypt v1`, AES-256-GCM) so S3 vendors cannot scan or inspect user media. Every file has a unique encryption key stored on the Worker. When streaming or downloading from S3, the Worker issues a short-lived **S3 Presigned URL + that file's encryption key** so clients stream directly from S3 (zero worker media bandwidth), decrypt client-side, and cache **decrypted** locally on-device. Local drives and transcodes stream through the Worker.
5. **Two First-Class Ingestion Modes (Zero File Moving):**
   - **Active "Import All" (Identify Before Upload):** Drop/select a local folder of mixed media targeting an S3 or remote source -> Prism identifies every file *before* uploading, warns on any unidentified items with an interactive cover-art metadata search picker, then writes per-file encryption keys to Postgres and runs parallel resumable uploads.
   - **Passive Folder-as-Source Scanning:** Attach an existing drive/folder as a Source -> files are **never moved or renamed**. Fast discovery makes every file immediately visible and playable by filename in **Pending Processing / Uncategorized** while ongoing background identification links them in Postgres.
6. **Multi-User Worker Model (Jellyfin-Style Simplicity):** A Worker supports multiple users (Admins and Members). Admins configure libraries, sources, TMDB keys, and users, granting per-library **Read** or **Read-Write** (upload/edit) permissions or promoting other users to Admin.
7. **Simple Optional 1:1 Relay:** Direct LAN and direct public-internet connections work with **no relay required**. An optional single-binary / Docker `prism-relay` lets **1 Worker publish to 1 Relay**, forwarding traffic cleanly from mobile, web, desktop, and future TV clients to that worker.
8. **Owned Media First (No Live RSS Streaming):** All six content types — including **Video and Audio-Only Podcasts** — are stored, owned media files living in your Prism sources.
9. **Three Purpose-Built Client Tabs:**
   - **`Watch`** (Netflix-style): Movies, TV Shows, Video Podcasts
   - **`Listen`** (Music/Audio-player style): Music, Audiobooks, Audio-Only Podcasts
   - **`Read`** (E-Reader style): EPUB and PDF
   - Plus **`Pending / Uncategorized`** for newly discovered or unmatched files.

### Initial Non-Goals
- Cross-worker library federation / worker-to-worker sharing
- Live TV / IPTV / DVR tuners or live external RSS podcast streaming
- Photo/video gallery & face recognition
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

    subgraph RelayLayer["Optional 1:1 Relay (Docker / Single Rust Binary)"]
        Relay["prism-relay (1 Relay -> 1 Worker, Pure Forwarder)"]
    end

    subgraph CloudStorage["S3 Object Storage (Per-File Encrypted to Prevent Scanning)"]
        S3["S3 / R2 / B2 / MinIO (Presigned Direct Stream & Multipart Upload)"]
    end

    subgraph WorkerNode["Prism Worker (Standalone Server or Desktop Tray Daemon)"]
        W_API["HTTPS / HTTP2 / WS API (Client & Admin)"]
        W_Core["Scanner / Identifier / Transcoder / Upload Orchestrator"]
        W_PG[("Real PostgreSQL (Managed Local Subprocess or External DATABASE_URL)")]
        W_Local[("Raw Local FS Sources (Unencrypted)")]
        W_API --- W_Core
        W_Core --- W_PG
        W_Core --- W_Local
    end

    Web -->|Direct LAN / Public HTTPS| W_API
    Desktop -->|Local IPC / Direct HTTPS| W_API
    Mobile -->|Direct LAN / Public HTTPS| W_API

    Web -.->|Optional Relay w/ Linkage Key| Relay
    Desktop -.->|Optional Relay w/ Linkage Key| Relay
    Mobile -.->|Optional Relay w/ Linkage Key| Relay
    W_API -.->|Optional 1:1 Outbound Tunnel| Relay

    W_Core -->|Metadata / Transcode Read / Multipart Complete| S3
    Web -->|Presigned URL + Per-File Key (Direct Decrypt)| S3
    Desktop -->|Presigned URL + Per-File Key (Direct Decrypt)| S3
    Mobile -->|Presigned URL + Per-File Key (Direct Decrypt)| S3
```

### 2.2 Core Components

| Component | Runtime / Packaging | Role |
|---|---|---|
| **Prism Worker (`prism-worker`)** | Standalone Rust binary (Linux/macOS/Windows, Docker, systemd) **or** supervised sidecar daemon inside the Desktop App | Runs managed local PostgreSQL subprocess (or connects to external Postgres), manages users/RBAC, libraries, sources, per-file S3 encryption keys, passive scanning, background identification (admin TMDB key, MusicBrainz, OpenLibrary, hashes), S3 presigned URL issuance, FFmpeg transcoding, upload orchestration, and optional 1:1 relay connection. |
| **Prism Relay (`prism-relay`)** | Optional standalone pure-Rust binary + official Docker image | Ultra-simple **1:1 forwarder** (1 relay serves 1 worker; 1 worker attaches to at most 1 relay). The worker maintains a persistent outbound tunnel to its relay; linked mobile/web/desktop/TV clients connect through the relay using a linkage key and talk end-to-end with the worker. Not needed for direct LAN/public connections. |
| **Prism Web Client** | Vite + React + TypeScript + shadcn/ui static bundle | Embedded inside `prism-worker` (`rust-embed`) or hosted standalone. Provides `Watch`, `Listen`, `Read`, `Pending / Uncategorized`, the "Import All" wizard, and the Admin Console. |
| **Prism Desktop App** | Tauri v2 wrapping the shared web bundle + Rust host | Native desktop player/reader (WebView + worker transcoding in V1) **plus** a start-with-system background daemon & system tray hosting `prism-worker`. Includes a local loopback decryptor for direct encrypted S3 playback and local folder picking/importing. |
| **Prism Mobile App** | Capacitor wrapping the shared web bundle + iOS/Android native plugins | Mobile player/reader with native background audio/lock-screen controls, native AVPlayer/ExoPlayer video (with native loopback S3 decryptor), local decrypted offline cache, and background resumable uploads. |

### 2.3 Media Delivery Priority

1. **Control & Auth:** Always Client -> Worker (direct LAN/public internet, or through the worker's optional 1:1 `prism-relay`).
2. **Direct S3 Streaming (Priority 1 for S3 Sources):**
   - For **direct-playable** media on S3 (encrypted OR unencrypted), the Worker returns a short-lived **S3 Presigned `GET` URL** + (if encrypted) that file's **per-file AES-256-GCM encryption key** and chunk metadata.
   - The client fetches aligned byte ranges directly from S3, decrypts on the fly, and plays/reads immediately — **0 bytes of media payload through the Worker or Relay!**
   - Each new download requests its own authorization. The offline vault stores **decrypted media**, not the per-file key.
3. **Worker Streaming & Transcoding (Priority 2):**
   - Used for **local disk sources** (raw local drives), **remuxes** (e.g., MKV -> fMP4 HLS), and **transcodes** (incompatible video/audio codecs or bitrate limits). When transcoding an encrypted S3 file, the Worker streams ranged encrypted chunks from S3, decrypts in memory, pipes to FFmpeg, and serves HLS fMP4 segments to the client.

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
│   ├── PHASE_1.md                    # Executable Phase 1 (V1) implementation goal prompt
│   ├── PROTOCOL.md                   # Wire specs (generated/maintained alongside prism-protocol)
│   └── CRYPTO.md                     # PrismCrypt v1 & Relay Linkage specification
│
├── crates/
│   ├── prism-core/                   # Domain IDs, models, config types, error enums, content types
│   ├── prism-crypto/                 # Ed25519 worker identity, relay linkage keys, Argon2id,
│   │                                 # PrismCrypt v1 (AES-256-GCM chunked AEAD), AES-SIV paths, keyring
│   ├── prism-storage/                # StorageDriver trait + LocalFs (raw), S3 (presigned GET/PUT +
│   │                                 # multipart), EncryptedS3<S3Driver>, path jail & staging
│   ├── prism-db/                     # sqlx PostgreSQL pool, embedded Postgres subprocess manager,
│   │                                 # migrations, tsvector/pg_trgm search, repositories
│   ├── prism-protocol/               # REST/WS/Relay DTOs, utoipa OpenAPI generator, event payloads
│   ├── prism-media/                  # Fast discovery scanner, pre-upload identification engine,
│   │                                 # filename/tag parsers (lofty, symphonia, epub, pdf), ffprobe,
│   │                                 # OpenSubtitles/AcoustID/frame hashes, metadata providers
│   │                                 # (admin TMDB, MusicBrainz, OpenLibrary, NFO/OPF), artwork/trickplay
│   ├── prism-transcode/              # FFmpeg runner, HW accel probing (VideoToolbox/NVENC/VAAPI/
│   │                                 # QSV/AMF), DirectS3/WorkerStream/Remux/Transcode decision engine,
│   │                                 # HLS fMP4 segmenter, session lifecycle & temp cache eviction
│   ├── prism-worker-lib/             # Composable Axum server (Client & Admin APIs, WS, Watch Party),
│   │                                 # auth/RBAC, upload orchestrator, job scheduler, optional 1:1
│   │                                 # relay client, embedded web UI
│   ├── prism-worker/                 # Standalone worker CLI binary (config, embedded PG, bootstrap)
│   ├── prism-relay/                  # Optional standalone 1:1 pure-Rust relay binary + Dockerfile
│   └── prism-cli/                    # Ops/admin CLI (key backup, offline scan, DB inspect, bench)
│
├── packages/
│   ├── api-client/                   # Auto-generated TS types from prism-protocol OpenAPI +
│   │                                 # typed HTTP/WS client, auth refresh, pre-upload identifier
│   │                                 # coordinator, parallel resumable encrypted S3 uploader
│   ├── ui/                           # Shared shadcn/ui components, Tailwind theme tokens,
│   │                                 # Watch (Netflix), Listen (Audio), Read (E-Reader) layouts,
│   │                                 # Pending/Uncategorized, "Import All" wizard, Admin panels
│   └── player/                       # Media & reader engines + client-side PrismCrypt v1 decryptor:
│                                     # - crypto/ (WebCrypto AES-256-GCM chunk decryptor + SW/loopback)
│                                     # - video/ (hls.js, libass WASM, trickplay, Watch Party sync)
│                                     # - audio/ (gapless music, playlists, audiobooks, podcasts)
│                                     # - reader/ (foliate-js EPUB, pdf.js ranged PDF, annotations)
│
├── apps/
│   ├── web/                          # Shared Vite + React + TanStack Router/Query web app
│   │                                 # (embedded in worker, hosted standalone, & bundled in apps)
│   ├── desktop/                      # Tauri v2 desktop app
│   │   ├── src-tauri/                # Tauri Rust host: tray icon, autostart, supervised prism-worker
│   │   │                             # daemon, local loopback S3 decryptor, OS media controls, IPC
│   │   └── tauri.conf.json
│   └── mobile/                       # Capacitor wrapper (iOS & Android)
│       ├── capacitor.config.ts
│       ├── ios/
│       ├── android/
│       └── plugins/                  # Native bridges (background audio, AVPlayer/ExoPlayer,
│                                     # local loopback S3 decryptor, decrypted offline cache,
│                                     # background chunked upload, Keychain/Keystore)
│
├── tests/
│   ├── fixtures/                     # Synthetic media test generators (video, audio, epub, pdf)
│   └── integration/                  # Embedded PG + External PG, MinIO encrypted S3, 1:1 relay E2E
└── deploy/
    ├── docker/                       # Dockerfile.worker (worker + ffmpeg + pg), Dockerfile.relay
    └── systemd/                      # Service units for standalone worker & relay
```

### Schema & Type Synchronization Pipeline
`prism-protocol` annotates Client and Admin API DTOs with `utoipa`. After a contract change, run `pnpm generate:api` and commit both `packages/api-client/openapi.json` and `packages/api-client/src/generated.ts`. Acceptance runs `pnpm check:api` to compare both files against fresh output without rewriting either one.

---

## 4. Data Model

### 4.1 Managed Embedded PostgreSQL Runtime (`prism-db`)
- **Zero-Config Default:** When `DATABASE_URL` is not provided, `prism-worker` initializes (via `initdb` on first boot) and supervises a private **PostgreSQL subprocess** (`pgdata` inside `<worker_data_dir>/pgdata`, bound to a local Unix domain socket on Linux/macOS or localhost loopback on Windows, with clean graceful shutdown on worker exit).
- **External PostgreSQL Mode:** Setting `DATABASE_URL=postgres://...` skips launching the local subprocess and connects `sqlx::PgPool` directly to the user's external Postgres database.
- **Benefits:** 100% real Postgres features everywhere (`UUID`, `TIMESTAMPTZ`, `JSONB`, `tsvector` + `GIN` search, `pg_trgm` fuzzy matching, concurrent MVCC scans + streaming, `SELECT ... FOR UPDATE SKIP LOCKED` durable job queues) with zero dual-dialect maintenance.

### 4.2 Entity Relationship Overview

```mermaid
erDiagram
    WORKER_CONFIG ||--o{ USERS : authenticates
    WORKER_CONFIG ||--o{ RELAY_LINKAGE_KEYS : issues
    WORKER_CONFIG ||--o{ STORAGE_CONNECTIONS : configures
    WORKER_CONFIG ||--o{ SOURCES : owns
    WORKER_CONFIG ||--o{ LIBRARIES : manages

    STORAGE_CONNECTIONS ||--o{ SOURCES : backs
    LIBRARIES }o--o{ SOURCES : attaches_via_library_sources
    SOURCES ||--o{ SOURCE_OBJECTS : indexes
    SOURCE_OBJECTS ||--o| FILE_ENCRYPTION_KEYS : encrypted_with_on_s3

    LIBRARIES ||--o{ MEDIA_ITEMS : catalogs
    MEDIA_ITEMS ||--o{ MEDIA_FILES : backed_by
    SOURCE_OBJECTS ||--o{ MEDIA_FILES : maps_to

    USERS ||--o{ USER_LIBRARY_PERMISSIONS : granted
    LIBRARIES ||--o{ USER_LIBRARY_PERMISSIONS : scopes

    USERS ||--o{ PLAYBACK_PROGRESS : tracks
    MEDIA_ITEMS ||--o{ PLAYBACK_PROGRESS : tracked_by
    USERS ||--o{ ANNOTATIONS : writes
    MEDIA_ITEMS ||--o{ ANNOTATIONS : annotated_on
    USERS ||--o{ PLAYLISTS : owns
```

### 4.3 Relational Schema Specification (PostgreSQL)

All primary keys use **UUIDv7** (`UUID`). Timestamps use `TIMESTAMPTZ`.

#### Worker Config, Users & Permissions
- **`worker_config`** (singleton row):
  - `worker_id` (`TEXT PK`, Ed25519 public-key fingerprint `wk_...`)
  - `display_name`, `public_key_ed25519` (`BYTEA`), `encrypted_private_key` (`BYTEA`)
  - `direct_endpoints` (`JSONB` — LAN/public URLs)
  - `relay_config` (`JSONB` — nullable single 1:1 relay URL + worker-to-relay auth secret)
  - `provider_secrets_encrypted` (`BYTEA` — worker-admin **TMDB API key** and optional provider keys, wrapped by Worker KEK)
  - `transcode_settings` (`JSONB`), `created_at`
- **`users`**:
  - `id`, `username` (`CITEXT UNIQUE`), `display_name`, `password_hash` (Argon2id), `is_admin` (`BOOLEAN`), `is_owner` (`BOOLEAN`), `is_disabled` (`BOOLEAN`), `max_bitrate_bps` (nullable), `content_rating_limit` (nullable), `preferences` (`JSONB`), `created_at`, `updated_at`
- **`sessions`**:
  - `id`, `user_id`, `refresh_token_hash`, `device_id`, `device_name`, `platform` (`web` | `desktop` | `ios` | `android` | `tv`), `relay_linkage_key_id` (`UUID FK`, nullable), `ip_addr`, `expires_at`, `revoked_at`, `last_seen_at`
- **`relay_linkage_keys`**:
  - `id`, `user_id`, `device_id`, `key_id` (`TEXT UNIQUE`), `key_hash` (`BYTEA` — BLAKE3 hash synced to the worker's 1:1 relay), `revoked_at`, `created_at`
- **`api_keys`**:
  - `id`, `user_id`, `name`, `key_prefix`, `key_hash`, `scopes` (`JSONB`), `expires_at`, `last_used_at`
- **`user_library_permissions`**:
  - `(user_id, library_id)` PK, `access_level` (`read` | `read_write`), `can_delete` (`BOOLEAN`), `can_download` (`BOOLEAN`)
  - *(Admins implicitly have full management & read-write access across all libraries unless explicitly scoped.)*

#### Storage, Sources & Per-File S3 Encryption Keys
- **`storage_connections`** (reusable S3 bucket credentials so multiple sources can point to different prefixes in the same bucket):
  - `id`, `name`, `kind` (`s3`), `endpoint_url`, `region`, `bucket`, `encrypted_credentials_blob` (`BYTEA` wrapped by Worker KEK), `path_style` (`BOOLEAN`), `presign_public_endpoint_url` (optional public/CDN endpoint for presigned URLs), `created_at`
- **`sources`**:
  - `id`, `name`, `driver_kind` (`local_fs` | `s3`), `storage_connection_id` (nullable for `local_fs`), `encrypt_s3` (`BOOLEAN` — default `true` for S3 to prevent vendor scanning; always `false` for `local_fs`), `s3_filename_mode` (`plaintext` | `aes_siv_segment`), `s3_path_key_wrapped` (`BYTEA`, nullable — only used if `aes_siv_segment` is enabled)
  - `root_path_or_prefix` (`TEXT` — normalized local folder path or S3 bucket prefix)
  - `canonical_locator` (`TEXT` — advisory deduplication key; NOT unique so multiple sources can intentionally target the exact same prefix/folder)
  - `access_mode` (`read_only` | `read_write`), `watch_enabled` (`BOOLEAN`), `scan_interval_secs`, `last_scanned_at`, `status` (`online` | `degraded` | `offline`), `last_error`
- **`source_objects`** (physical file inventory — never moves or renames files):
  - `id`, `source_id`, `relative_path` (`UNIQUE(source_id, relative_path)`), `filename` (`TEXT`), `size_bytes` (plaintext size), `ciphertext_size_bytes` (nullable, populated for encrypted S3), `etag_or_mtime`, `content_fingerprint` (BLAKE3 head+mid+tail+size), `media_hashes` (`JSONB` — OpenSubtitles 64-bit hash, optional AcoustID/keyframe hashes), `mime_type`, `detected_kind` (`video` | `audio` | `ebook` | `subtitle` | `artwork` | `sidecar` | `unknown`), `processing_state` (`discovered` | `probing` | `identifying` | `ready` | `uncategorized` | `failed`), `processing_error`, `is_missing`, `discovered_at`, `updated_at`
- **`file_encryption_keys`** (1:1 with encrypted S3 `source_objects` — every uploaded S3 file has its own unique key!):
  - `source_object_id` (`UUID PK FK`), `cipher_suite` (`aes256gcm_v1`), `chunk_size_bytes` (`INTEGER`, default `65536`), `file_salt` (`BYTEA`, 32 bytes), `wrapped_file_key` (`BYTEA` — unique 256-bit AES key wrapped by Worker KEK), `kek_version` (`INTEGER`), `created_at`

#### Libraries & Source Attachment
- **`libraries`**:
  - `id`, `name`, `content_type` (`mixed` | `movies` | `tv` | `music` | `audiobooks` | `podcasts` | `ebooks`), `description`, `default_upload_source_id`, `default_upload_subpath`, `metadata_config` (`JSONB`), `scanner_config` (`JSONB`), `created_at`
- **`library_sources`** (core many-to-many join):
  - `(library_id, source_id)` PK, `priority`, `include_globs` (`JSONB`), `exclude_globs` (`JSONB`), `allow_uploads` (`BOOLEAN`), `added_at`

#### Logical Media Catalog & Content-Type Extensions
- **`media_items`**:
  - `id`, `library_id`, `parent_id` (Episode -> Season -> Series; Track -> Album -> Artist; Podcast Episode -> Podcast Show), `item_kind` (`movie` | `series` | `season` | `episode` | `artist` | `album` | `track` | `audiobook` | `podcast_show` | `podcast_episode` | `ebook` | `unclassified_video` | `unclassified_audio` | `unclassified_ebook`)
  - `client_tab` (`watch` | `listen` | `read` | `pending`), `identification_state` (`pending` | `matched` | `uncategorized` | `manual`), `title`, `sort_title`, `original_title`, `overview`, `release_date`, `year`, `duration_ms`, `rating_community`, `content_rating`, `external_ids` (`JSONB`), `metadata_locked`, `search_tsv` (`TSVECTOR` + GIN index), `added_at`, `updated_at`
- **Type-Specific Extension Tables** (1:1 with `media_items.id`):
  - **`movie_details`**: `item_id PK`, `tagline`, `runtime_ms`, `collection_name`, `studio`, `trailer_url`
  - **`series_details`**: `item_id PK`, `status`, `network`
  - **`season_details`**: `item_id PK`, `season_number`
  - **`episode_details`**: `item_id PK`, `season_number`, `episode_number`, `absolute_number`, `intro_start_ms`, `intro_end_ms`, `credits_start_ms`
  - **`artist_details`**: `item_id PK`, `country`, `biography`
  - **`album_details`**: `item_id PK`, `album_type`, `label`, `disc_count`, `track_count`
  - **`track_details`**: `item_id PK`, `disc_number`, `track_number`, `bpm`, `replaygain_track_db`, `replaygain_album_db`, `lyrics_synced`, `lyrics_plain`, `lossless`
  - **`audiobook_details`**: `item_id PK`, `subtitle`, `series_name`, `series_sequence`, `isbn`, `asin`, `publisher`, `language`, `chapters` (`JSONB`)
  - **`podcast_show_details`**: `item_id PK`, `host_or_author`, `language`, `explicit`, `description`
  - **`podcast_episode_details`**: `item_id PK`, `media_kind` (`audio` | `video`), `published_at`, `episode_number`, `season_number`, `show_notes`, `chapters` (`JSONB`), `transcript_text`
  - **`ebook_details`**: `item_id PK`, `format` (`epub` | `pdf`), `epub_version`, `is_fixed_layout`, `has_drm`, `page_count`, `word_count`, `series_name`, `series_sequence`, `isbn`, `publisher`, `language`, `toc` (`JSONB`)
- **Shared Metadata & Physical Linkage:**
  - **`people`**, **`media_credits`**, **`genres`**, **`tags`**, **`media_tags`**
  - **`media_files`**: `id`, `item_id`, `source_object_id`, `role` (`primary` | `version` | `audiobook_part` | `subtitle` | `artwork` | `sidecar`), `version_label`, `part_index`, `container`, `video_codec`, `audio_codec`, `width`, `height`, `hdr_format`, `bitrate_bps`, `sample_rate`, `bit_depth`, `channels`, `language`, `is_default`, `is_forced`, `is_sdh`, `probe_data` (`JSONB`)
  - **`content_artifacts`**: Content-addressed cache (`content_fingerprint`, `artifact_kind`: `poster` | `backdrop` | `thumb` | `trickplay` | `waveform`, `cache_path`, `size_bytes`)

#### User State, Playlists, Annotations, Imports & Jobs
- **`playback_progress`** (`(profile_key, item_id)` PK since Phase 6: `user_id`, `profile_id` (NULL = the main profile) and a generated `profile_key`): `position_ms`, `ebook_locator`, `percent_complete`, `playback_rate`, `completed`, `play_count`, `selected_audio_stream`, `selected_subtitle_stream`, `last_played_at`, `client_updated_at` (when the device made the write; newest wins), `updated_at`. `user_item_ratings` and `user_item_prefs` are keyed per profile the same way.
- **`launch_states`** (`profile_key`, `device_id`, `platform`, `state` JSON, `client_updated_at`): where each profile was on each device, for resume on launch.
- **`annotations`** (`id`, `user_id`, `item_id`, `kind`: `bookmark` | `highlight` | `note`, `locator`, `quote_text`, `note_text`, `color`)
- **`playlists` & `playlist_items`** (music/audio playlists, smart rule playlists, shared/collaborative worker playlists)
- **`collections` & `collection_items`** (custom Watch collections & Read bookshelves)
- **`import_batches` & `import_entries`** (tracks active "Import All" client sessions: pre-upload identification status, chosen metadata match, manual override, linked upload session)
- **`upload_sessions`** (`id`, `user_id`, `target_library_id`, `target_source_id`, `relative_path`, `plaintext_size_bytes`, `ciphertext_size_bytes`, `received_bytes`, `chunk_size_bytes`, `staging_handle`, `pre_identified_metadata` (`JSONB`), `wrapped_file_key` (`BYTEA`), `state`, `expires_at`)
- **`jobs`** (PostgreSQL `FOR UPDATE SKIP LOCKED` queue: `scan_source`, `probe_object`, `identify_item`, `enrich_metadata`, `generate_trickplay`, `cleanup_uploads`)

---

## 5. APIs & Protocols (Clients, Workers, Relay)

### 5.1 Client-to-Worker API (`/api/v1/*`)

| Domain | Endpoints | Notes |
|---|---|---|
| **Info & Auth** | `GET /api/v1/info`<br>`POST /api/v1/auth/login`<br>`POST /api/v1/auth/refresh`<br>`POST /api/v1/auth/logout`<br>`GET /api/v1/auth/me`<br>`POST /api/v1/auth/relay-key` | Login issues access JWT (15 min), rotating refresh token, and (when a relay is configured) a device-bound **Relay Linkage Key**. |
| **Tab Views & Browsing** | `GET /api/v1/watch/home` (Movies, TV, Video Podcasts)<br>`GET /api/v1/listen/home` (Music, Audiobooks, Audio Podcasts)<br>`GET /api/v1/read/home` (EPUB, PDF)<br>`GET /api/v1/pending` (Pending Processing & Uncategorized)<br>`GET /api/v1/libraries`<br>`GET /api/v1/libraries/{id}/items`<br>`GET /api/v1/items/{id}` & `/children`<br>`GET /api/v1/search?q=...&tab=...` | All tab views respect user library permissions and support `?library_id=...` filtering. `/api/v1/pending` exposes newly discovered local files immediately by filename. |
| **Metadata Search & Identification** | `POST /api/v1/identify/probe` (Pre-upload candidate lookup by filename/tags/hash)<br>`GET /api/v1/identify/search?kind=...&q=...` (Rich cover-art + synopsis search via TMDB/MusicBrainz/OpenLibrary)<br>`POST /api/v1/items/{id}/identify` (Bind/override match in DB)<br>`PATCH /api/v1/items/{id}/metadata` (edit and lock)<br>`GET/POST /api/v1/items/{id}/artwork` (catalog artwork for the item)<br>`GET /api/v1/items/{id}/missing-episodes`<br>`POST /api/v1/pending/apply-suggestions` & `/pending/identify-group` | Powers BOTH the **"Import All" pre-upload resolution UI** (before uploading to S3!) and manual identification of passive local-folder items, plus the metadata editor, Fix match and Pending's bulk actions (Phase 6). |
| **Playback & Direct S3 Streaming** | `POST /api/v1/playback/session`<br>`POST /api/v1/playback/session/{id}/renew`<br>`GET /api/v1/stream/{file_id}` (Worker Byte-Range)<br>`GET /api/v1/transcode/{session_id}/master.m3u8`<br>`GET /api/v1/transcode/{session_id}/{variant}/{seg}.m4s`<br>`DELETE /api/v1/transcode/{session_id}`<br>`GET /api/v1/subtitles/{file_id}`<br>`GET /api/v1/artifacts/{artifact_id}` | `POST /playback/session` returns:<br>• `delivery: "s3_direct"` -> Presigned S3 `GET` URL + optional `decryption: { cipher, chunk_size, file_salt, file_key_b64 }` (the client uses the key in memory for this stream)<br>• `delivery: "worker_stream"` -> Worker HTTP Range stream (local drive)<br>• `delivery: "worker_hls"` -> Worker FFmpeg remux/transcode |
| **Ebook Access** | `POST /api/v1/ebooks/{item_id}/session`<br>`GET /api/v1/ebooks/{item_id}/file` (Worker Byte-Range)<br>`GET /api/v1/ebooks/{item_id}/epub/resource/{*path}` | `/ebooks/{id}/session` returns `s3_direct` (presigned URL + per-file key for client-side decrypted range reads in `pdf.js`/`foliate-js`) or `worker_stream` for local drives. |
| **Import & Resumable Uploads** | `GET /api/v1/uploads/targets` (writable library/source pairs)<br>`POST /api/v1/uploads` (registers file + pre-identified metadata + allocates per-file S3 encryption key)<br>`HEAD /api/v1/uploads/{id}`<br>`PATCH /api/v1/uploads/{id}` (worker-proxied chunk for local/remote drives)<br>`GET /api/v1/uploads/{id}/parts/{n}/presign` (direct client-to-S3 multipart upload URL)<br>`POST /api/v1/uploads/{id}/complete`<br>`DELETE /api/v1/uploads/{id}` | Supports parallel resumable uploads to both local drives (including another computer's worker drive) and encrypted S3 sources (client encrypts chunks with the worker-assigned per-file key and uploads directly to S3 via presigned multipart URLs, OR streams through worker). |
| **Progress, Playlists & Annotations** | `PUT /api/v1/progress/{item_id}` & `POST /api/v1/progress/batch`<br>`GET/PUT /api/v1/me/launch-state`<br>`GET/POST/PATCH/DELETE /api/v1/items/{id}/annotations`<br>`GET/POST/PATCH/DELETE /api/v1/playlists`<br>`GET/POST/PATCH/DELETE /api/v1/collections` | Cross-device watch/listen/read sync per profile, offline queue flush (each write carries its device time; a stale one is refused with the newer position), resume on launch, playlists, and highlights/notes. |
| **Real-Time & Watch Together (WS)** | `GET /api/v1/ws` | Pushes `source.file_discovered`, `item.identified`, `scan.progress`, `upload.progress`, `progress.synced`, and (Phase 3) **Watch Party** room events (`party.state`, `party.buffer_ready`, `party.sync_tick`, `party.seek`). Since Phase 6 each socket gets only the events its user and profile may see (library access, Kids limits, the profile that made a change, admins for jobs), and clients reconnect with backoff and a fresh token. |

### 5.2 Management / Admin API (`/api/v1/admin/*`)
Protected by `is_admin = true`:
- **Settings:** `GET/PUT /admin/settings/providers` (worker admin **TMDB API key**), `GET/PUT /admin/settings/relay` (single 1:1 relay URL + secret), `GET /admin/system/hwaccel`, `GET /admin/jobs`.
- **Storage, Sources & Libraries:** CRUD `/admin/storage-connections`, `POST /admin/storage-connections/{id}/test-cors`, CRUD `/admin/sources`, `POST /admin/sources/{id}/browse`, `POST /admin/sources/{id}/scan`, CRUD `/admin/libraries`, `PUT /admin/libraries/{id}/sources`.
- **Users & Access Control:** CRUD `/admin/users`, `PUT /admin/users/{id}/permissions` (grant `read` / `read_write` per library or toggle `is_admin`), revoke sessions & relay linkage keys.

### 5.3 Optional Simple 1:1 Relay Protocol (`prism-relay`)

`prism-relay` is intentionally minimal: **1 relay forwards exclusively to 1 worker**, and **1 worker connects to at most 1 relay**. Shipped as a Docker image (`ghcr.io/.../prism-relay`) and standalone pure-Rust binary.

```mermaid
sequenceDiagram
    participant C as Linked Client (Mobile / Web / Desktop / TV)
    participant R as prism-relay (1:1 Docker / Binary)
    participant W as Prism Worker (Behind NAT)

    W->>R: Persistent Outbound QUIC (or WSS/TLS fallback) Tunnel + Worker Secret Auth
    W->>R: Sync Allowed Client Linkage Key Hashes
    R-->>W: Ready (Forwarding active for this worker)

    C->>R: Connect + Present Linkage Key Proof (key_id + HMAC(linkage_key, nonce))
    R->>R: Verify client was previously linked to this worker
    R->>W: Open Multiplexed Stream & Forward Raw Encrypted Bytes
    C->>W: End-to-End TLS + Normal /api/v1/* API & WS
    W-->>C: Metadata, Local Streams, or Direct S3 Presigned URL + File Key
```

- **Zero Relay Required:** If the client can reach the worker over LAN or direct public HTTPS/domain, `prism-relay` is never involved.
- **Zero Plaintext Exposure:** End-to-end TLS terminates at the Worker; the relay only checks the linkage-key gate and forwards encrypted frames.
- **Minimal Relay Bandwidth for S3:** Even when connected through the relay, S3 media plays directly from S3 via presigned URLs — only tiny JSON API calls traverse the relay!

---

## 6. Authentication, Users & Permissions

### 6.1 Worker-Scoped Multi-User Auth
- **First-Run Bootstrap:** Standalone worker prints a one-time bootstrap setup token (or reads env vars) to create the initial Owner/Admin account. Desktop app auto-provisions the local Owner account on first launch for instant onboarding.
- **Credentials & Tokens:** Argon2id password hashing; 15-minute Ed25519-signed access JWTs; rotating 256-bit opaque refresh tokens with reuse detection.
- **Multi-Worker Client Switcher:** Users who happen to have accounts on two separate workers can switch between them in the client app, with separate isolated tokens and linkage keys per worker.

### 6.2 Roles & Per-Library Permissions
- **Owner / Admin (`is_admin = true`):**
  - Can create, edit, and delete **Libraries** and **Sources** (local folders & S3 prefixes).
  - Can configure the worker's **TMDB API key**, transcoding settings, and optional 1:1 **Relay**.
  - Can create/manage other **Users**, promote/demote other **Admins**, and grant each user **`read`** or **`read_write`** access on individual libraries (plus optional bitrate cap / content-rating limit).
- **Member (`is_admin = false`):**
  - Sees only the libraries granted to them in `user_library_permissions`.
  - Can browse, stream, download, track personal watch/listen/read progress, and create personal playlists/annotations.
  - Can **Import / Upload** media into any library where they hold **`read_write`** permission (targeting any `read_write` source attached to that library).

---

## 7. Storage Layer, S3 Encryption, Direct Streaming & Ingestion

### 7.1 `StorageDriver` Implementations (`prism-storage`)
1. **`LocalFsDriver` (Raw, Unencrypted):**
   - Root-jailed local folder access (blocks `..`, symlink escapes).
   - Real-time filesystem watching via `notify`.
   - Local files are **never encrypted** and **never moved/renamed** by Prism.
   - Uploads stage in `.prism-tmp/` and commit via atomic rename.
2. **`S3Driver` (AWS S3, Cloudflare R2, Backblaze B2, MinIO, Wasabi):**
   - Reusable `storage_connections` allow multiple sources to point at different prefixes (or the exact same prefix) of one bucket.
   - Native SigV4 **Presigned `GET` URLs** and **Presigned Multipart `UploadPart` URLs**.
   - Built-in Admin UI CORS check + copyable CORS configuration snippet.
3. **`EncryptedS3Driver` (Default for S3 Sources — Anti-Scanning Protection):**
   - Wraps `S3Driver` using **`PrismCrypt v1`** with a **unique random 256-bit AES-256-GCM key per file** stored in `file_encryption_keys`.
   - Prevents storage vendors from scanning, fingerprinting, or inspecting media stored in S3.

### 7.2 `PrismCrypt v1` — Per-File Random-Access AES-256-GCM Format

Chosen specifically so **both Rust backends and browser/mobile/desktop clients** decrypt at hardware-accelerated native speed (**WebCrypto `crypto.subtle` AES-GCM** on web + AES-NI / ARMv8 Crypto in Rust/native!):

- **Per-File Key:** Each uploaded S3 file generates a fresh CSPRNG 256-bit `file_key` + 32-byte `file_salt`, stored wrapped in `file_encryption_keys` on the Worker.
- **Binary Layout:**
  ```text
  +-------------------------------------------------------------------+
  | Header (64 bytes, authenticated as AAD for every chunk)           |
  |  [0..8]   Magic: "PRSMENC1"                                       |
  |  [8]      Version: 0x01                                           |
  |  [9]      CipherSuite: 0x01 (AES-256-GCM)                         |
  |  [10..14] ChunkPlaintextSize: u32 LE (default 65,536 bytes)       |
  |  [14..16] Flags / Reserved: u16 LE                                |
  |  [16..48] FileSalt: 32 random bytes                               |
  |  [48..64] HeaderMAC / KeyCheck: 16 bytes                          |
  +-------------------------------------------------------------------+
  | Chunk 0: Ciphertext (<= 65,536 B) || GCM Tag (16 B)               |
  | Chunk 1: Ciphertext (<= 65,536 B) || GCM Tag (16 B)               |
  | ...                                                               |
  | Chunk N: Ciphertext (<= 65,536 B) || GCM Tag (16 B) [is_final=1]  |
  +-------------------------------------------------------------------+
  ```
- **Nonce & AAD:**
  - `nonce_12B = HKDF/BLAKE3(file_salt || chunk_index_u64_le)[0..12]` (guaranteed unique because every file has its own random `file_key` and `chunk_index` is strictly monotonic).
  - `AAD = header[0..64] || chunk_index_u64_le || is_final_u8` (prevents chunk reordering, cross-file splicing, header tampering, and truncation).
- **O(1) Seek & Plaintext Math:**
  - $H = 64$, $P = 65536$, $C = P + 16 = 65552$.
  - $K = \lceil (S_{enc} - H) / C \rceil$, $S_{plain} = (S_{enc} - H) - 16K$ (0-byte files emit 1 empty final chunk -> $S_{enc} = 80$).
  - Any plaintext range `[start, end)` maps in O(1) to ciphertext range `[H + (start / P) * C, min(S_enc, H + ((end - 1) / P + 1) * C))` — a **single S3 ranged `GET`**!
- **Optional S3 Filename Obfuscation:** `plaintext` (or UUID object key like `<prefix>/<object_id>.prismenc` so S3 doesn't even see movie/song titles in object keys! Using `<prefix>/<object_id>.prismenc` for Prism-uploaded S3 files is dead-simple, leaks zero title/filename metadata to S3, and requires zero complex SIV path crypto while preserving folder structure cleanly in Postgres!).

### 7.3 Client-Side Direct S3 Decryption & Local Decrypted Caching
When streaming or downloading an encrypted S3 file:
1. Client requests playback/download session from Worker -> Worker authorizes user and returns `{ presigned_url, expires_at, encryption: { file_key_b64, file_salt_b64, chunk_size, plaintext_size } }`.
2. **File keys:** Keep the key in memory for the authorized operation. The shared client removes legacy `prism_file_key:` entries from local storage at startup and sign-out. Reopening a file gets a fresh session, not a saved key.
3. **Zero-Worker-Bandwidth Streaming:**
   - **Desktop (Tauri) & Mobile (Capacitor):** Built-in lightweight **local loopback HTTP proxy (`127.0.0.1:<ephemeral_port>`)** running inside the app's native Rust/Swift/Kotlin layer. `<video>`, `<audio>`, AVPlayer, ExoPlayer, and `pdf.js` issue standard `Range` requests to `http://127.0.0.1:<port>/stream/<token>` -> the local proxy fetches the aligned ciphertext range directly from the S3 Presigned URL, decrypts AES-256-GCM at native speed, and returns plaintext `206 Partial Content`!
   - **Web Browser:** Lightweight **ServiceWorker range decryptor** (or direct `fetch` + WebCrypto `crypto.subtle` range transport for `pdf.js`/`foliate-js`/MSE) doing the exact same direct S3 fetch + WebCrypto AES-256-GCM decryption, with seamless fallback to Worker decryption if ServiceWorkers are restricted.
4. **Offline Downloads:** When a user downloads media for offline use on Desktop/Mobile/Web, the client streams encrypted chunks from S3, decrypts them, and writes the **decrypted** media file directly into its local device cache for instant zero-CPU offline playback!

### 7.4 Dual Ingestion Workflows: "Import All" vs Passive Source Scanning

#### Workflow A: Active "Import All" (Identify-Before-Upload to S3 or Remote Source)

```mermaid
flowchart LR
    A["1. Select Local Folder / Files + Pick Destination Source (e.g. S3)"] --> B["2. Local Pre-Scan & Auto-Identify: Filename + Tags + Fast Hash -> TMDB / MusicBrainz / OpenLibrary"]
    B --> C{"All Files Identified?"}
    C -->|Identified| D["Ready Queue (Green): Cover Art, Title, Year"]
    C -->|Unidentified / Ambiguous| E["Hold & Warn User: Interactive Cover-Art Search Modal (Match / Upload Unidentified / Skip)"]
    E --> D
    D --> F["3. Parallel Resumable Upload: Worker stores metadata + per-file key in PG; Client encrypts & uploads to S3"]
    F --> G["4. Instant Catalog Availability in Watch / Listen / Read"]
```

- **Why this workflow shines:** Users can dump a messy folder containing movies, music, and ebooks, click **Import All**, let Prism identify everything locally *before* uploading gigabytes to S3, quickly resolve the 1 or 2 weird filenames using visual cover-art search cards, and then walk away while parallel resumable encrypted uploads run in the background!

#### Workflow B: Passive Folder-as-Source Scanning (Attached Local Drive / Existing Bucket)
1. **Fast Walk (Seconds):** Lists all files -> inserts `source_objects` with `processing_state = discovered`.
2. **Immediate Availability:** Every file is immediately visible and playable by filename inside **`Pending / Uncategorized`** without waiting for background jobs — and files are **never moved or renamed**.
3. **Ongoing Background Identification:** Background jobs continuously probe (`lofty`, `epub`/`pdf`, `ffprobe`), hash (OpenSubtitles 64 KiB hash, optional AcoustID/keyframe hash), and query external providers (admin TMDB, MusicBrainz, OpenLibrary) to link items into `Watch`, `Listen`, and `Read`. Unmatched files remain playable in `Uncategorized` with the same 1-click visual metadata search modal.

---

## 8. Media Handling Per Content Type

### 8.1 Movies (`Watch` Tab)
- **Identification:** Filename/folder parser (title, year, edition, multi-version grouping), `.nfo` sidecars, OpenSubtitles 64 KiB head/tail hash, **worker-admin TMDB API key**.
- **Probing & Artwork:** `ffprobe` (cached by `content_fingerprint`), WebP posters/backdrops, trickplay sprite sheets + WebVTT for timeline scrubbing, external subtitles (`.srt`, `.vtt`, `.ass`, `.sup`).
- **Playback & Worker Transcoding (`prism-transcode`):**
  1. **Direct S3 Encrypted/Raw Play** (Priority 1 — presigned URL + client-side decryption).
  2. **Worker Direct Play** (local drives).
  3. **Worker Remux** (MKV -> HLS fMP4 `-c copy`, <2% CPU).
  4. **Worker Audio-Only Transcode** (TrueHD/DTS -> AAC/Opus).
  5. **Worker Adaptive HLS Transcode** (HDR->SDR tonemapping, HW accel auto-probed: VideoToolbox, NVENC, QSV, VAAPI, AMF -> software `libx264`/`libsvtav1`).
  - ASS/SSA subtitles rendered client-side via `libass`/SubtitlesOctopus WASM to avoid unnecessary video transcoding.

### 8.2 TV Shows (`Watch` Tab)
- **Identification & Grouping:** `Series -> Season -> Episode` (`S01E01`, multi-episode `S01E01-E02`, Specials, daily dates, anime absolute numbering), worker-admin TMDB API key + `.nfo`. Seamlessly merges episodes of the same show across multiple sources (e.g., Season 1 on local drive + Season 2 on encrypted S3).
- **Playback UX:** Netflix-style Continue Watching & "Up Next" auto-play, per-series sticky audio/subtitle language preferences, chapter/fingerprint Intro & Credits Skip (Phase 3).

### 8.3 Music (`Listen` Tab)
- **Scanning:** Pure-Rust **`lofty`** + **`symphonia`** (FLAC, MP3, M4A/ALAC, Ogg, Opus, WAV, WavPack) — zero `ffprobe` process overhead.
- **Metadata:** Embedded tags + folder art + `.lrc` synced lyrics + ReplayGain, enriched via **MusicBrainz + Cover Art Archive** (and AcoustID fallback).
- **Playback:** Gapless queue, lossless direct play (direct encrypted S3 or worker), optional mobile bandwidth Opus transcode, playlists & smart playlists (Phase 3), synced lyrics.

### 8.4 Audiobooks (`Listen` Tab)
- **Layouts:** Single-file chaptered (`M4B`, `M4A`, chaptered `MP3`, `Opus`) AND multi-file folder audiobooks merged into a unified virtual timeline in Postgres without touching files.
- **Metadata:** Embedded tags + `metadata.json`/`.opf` + **OpenLibrary / Audnexus / Google Books**.
- **Playback:** Millisecond-accurate resume sync, per-book playback speed (`0.75x`–`3.0x`), chapter sheet, sleep timer (duration or end-of-chapter), timestamped bookmarks/notes, 15s/30s lock-screen skip controls.

### 8.5 Podcasts — Stored Video (`Watch`) & Audio-Only (`Listen`)
- **Owned Storage Model:** Podcasts are stored files imported/uploaded or scanned from Prism sources (local drives or encrypted S3) — never dependent on live external RSS servers.
- **Grouping & Metadata:** Grouped into `Podcast Show -> Episode` using embedded tags (podcast/album/artist/title/description/date/chapters), folder structure, or manual metadata during "Import All".
- **Dual-Tab Playback:**
  - **Video podcasts** appear in **`Watch`** (full video player + seamless minimize-to-background-audio when locking a phone or switching tabs).
  - **Audio-only podcasts** appear in **`Listen`** alongside Music and Audiobooks with playback speed, chapter navigation, show notes, and episode queues.

### 8.6 Ebooks — EPUB & PDF (`Read` Tab)
- **Scanning (Pure Rust):** `zip` + `quick-xml` for EPUB 2/3 (OPF metadata, spine, TOC, cover extraction, DRM detection flag); `lopdf` (+ optional `pdfium-render` cover thumbnails) for PDF.
- **Metadata:** Embedded OPF/PDF metadata + Calibre `.opf` + **OpenLibrary / Google Books**.
- **Reader Engines (`packages/player/reader`):**
  - **EPUB (`foliate-js`):** Reflowable & fixed-layout EPUB2/3, paginated & scroll modes, typography/font controls, themes (Light/Sepia/Dark/OLED), TOC, in-book search, CFI progress sync.
  - **PDF (`pdf.js`):** Progressive HTTP Byte-Range loading (working directly against encrypted S3 via client-side range decryption!), fit-width/fit-page/two-page spread, dark/invert mode, outline & page thumbnails, page + scroll sync.
  - Highlights, bookmarks, and notes synced via `annotations` (Phase 3).

---

## 9. Client Applications (Web, Desktop, Mobile)

### 9.1 Shared Frontend Architecture (`apps/web` + `packages/*`)
- **Stack:** Vite, React 19, TypeScript (strict), Tailwind CSS v4, **shadcn/ui** (Radix UI), TanStack Router, TanStack Query, Zustand.
- **Navigation & Tab Experiences:**

| Tab / Surface | Content | UX Paradigm |
|---|---|---|
| **`Watch`** | Movies, TV Shows, Video Podcasts | **Netflix-Style Streaming App:** Hero banner, horizontal swimlanes (Continue Watching, Up Next, Movies, TV Series, Video Podcasts, Collections), detail modals with cast & season/episode picker, cinema player, Watch Party room bar (Phase 3). |
| **`Listen`** | Music, Audiobooks, Audio-Only Podcasts | **Music / Audio-Player App:** Sub-views (`Music`, `Audiobooks`, `Podcasts`, `Playlists`, `Queue`), album grids & track tables, persistent bottom mini-player + expandable Now Playing sheet (album art, synced lyrics, chapters, speed, sleep timer). |
| **`Read`** | EPUB Ebooks, PDFs | **E-Reader App:** Bookshelf & cover grid (Currently Reading w/ progress rings, Series, Collections, Highlights), distraction-free full-screen reader with typography/themes/TOC drawer. |
| **`Pending / Uncategorized`** | Discovered / unmatched local files | **Instant File Browser:** Immediately playable/readable by filename while background identification runs; 1-click visual metadata search & match modal. |
| **Global Tools** | **Import All Wizard**, Search (`Cmd+K`), Admin Console | Folder/batch importer with pre-upload identification & cover-art matcher; parallel upload progress drawer; Library/Source/User/TMDB/Relay admin UI. |

### 9.2 Web Client
- Served embedded inside `prism-worker` (`rust-embed`) or hosted statically as a PWA. Uses WebCrypto AES-256-GCM + ServiceWorker range decryptor for direct encrypted S3 playback.

### 9.3 Desktop App (Tauri v2) + System Tray Worker Daemon
- **V1 Playback:** WebView player + local Rust loopback decryptor (for direct encrypted S3 playback) + worker-side FFmpeg remux/transcoding.
- **Start-with-System Tray Daemon:** Bundles `prism-worker` as a managed sidecar process; launches silently in `--tray` at OS login (`tauri-plugin-autostart`). Closing the UI window frees WebView RAM while `prism-worker` (and its embedded Postgres subprocess) keeps running in the background serving mobile/web clients and ongoing scan/upload jobs.
- **Desktop Integration:** Native folder picker for both **Local Sources** and **"Import All"**, drag-and-drop directory trees, OS media keys / Now Playing (`souvlaki`), local decrypted offline cache.

### 9.4 Mobile App (Capacitor — iOS & Android)
- **Native Plugins:**
  - Native loopback AES-256-GCM decryptor bridging AVPlayer (iOS) / Media3 ExoPlayer (Android) directly to encrypted S3 presigned URLs.
  - Native background audio & lock-screen controls (`AVAudioSession` / `MediaSessionService`) with 15s/30s seek for audiobooks/podcasts.
  - Local decrypted offline cache vault with progress sync on reconnect.
  - Native background resumable uploads (`URLSession` / `WorkManager`) & Keychain/Keystore secure token + relay linkage key storage.

---

## 10. Phased Development Roadmap & Done Criteria

Rather than building everything horizontally at once (which delays usable software) or building throwaway prototypes, Prism is structured into **6 deliberate vertical phases** where every phase ships a genuinely daily-drivable product milestone.

### Phase Overview & Boundary Rationale

| Phase | Headline Goal | Core Scope | Why This Boundary |
|---|---|---|---|
| **Phase 1 (V1)** | Daily-Driver `Watch` Platform, Encrypted S3 & Desktop Daemon | Real embedded/external Postgres, Auth/RBAC, Libraries & Sources, `PrismCrypt v1` direct encrypted S3 streaming, FFmpeg worker transcoding, "Import All" + Passive Scan (`Pending / Uncategorized`), Netflix-style `Watch` tab (Movies + TV Shows), Web + Tauri Desktop tray daemon, optional 1:1 `prism-relay` Docker/binary | Movies & TV share ~90% of the pipeline (TMDB, `ffprobe`, FFmpeg, `Watch` UI), and shipping the simple 1:1 relay + Tauri daemon proves the full production spine and gives a real daily-driver video server right away. Detailed execution brief: [`docs/PHASE_1.md`](./PHASE_1.md). |
| **Phase 2** | Complete Media Coverage (`Listen`, `Read`, Podcasts) & Mobile App | `Listen` tab (Music, Audiobooks, Audio-Only Podcasts), Video Podcasts in `Watch`, `Read` tab (EPUB + progressive ranged PDF), unified 6-type "Import All", Capacitor iOS & Android apps (background audio, native video + loopback S3 decryptor, decrypted offline cache) | Mobile's killer use cases are commuting with Music, Audiobooks, Podcasts, and offline Ebooks — landing Capacitor right when `Listen` and `Read` arrive makes Mobile compelling on day one. |
| **Phase 3** | Social, Rich UX & Power-User Polish | Watch Together (synchronized rooms w/ buffer barriers & drift nudging), Music Playlists & Smart Playlists, synced lyrics & ReplayGain, Ebook/Audiobook Highlights & Notes, Intro/Credits Skip, Collections, parental/kids profiles, opt-in AcoustID & keyframe hashing | Focuses dedicated effort on delight and social polish once the core 6-type platform is stable across Web, Desktop, and Mobile. |
| **Phase 4** | Living Room, Native Codecs & Ecosystem | Apple TV / Android TV apps, Chromecast & AirPlay, optional native `libmpv` desktop engine toggle, smart offline auto-sync rules, CarPlay & Android Auto, CBZ/CBR comics, `prism-cli` ops/backup tooling | Extends the mature ecosystem onto TVs, cars, and enthusiast hardware without blocking V1–V3 velocity. |
| **Phase 5** | Refinements Before Hardware Testing | Custom Chromecast receiver that decrypts on the device, AirPlay from Listen, car playback without the app open, background offline sync on phones, libmpv tracks and subtitles, performance and UX fixes from an audit, search, seek-bar previews, Up Next, per-book speed | Finishes what can be built and tested on one Mac before Phase 4's hardware testing, so that testing covers the finished features. Brief: [`docs/PHASE_5.md`](./PHASE_5.md). |
| **Phase 6** | Identification, Sync & UI Polish | Identification benchmark, video name parsing v2, S3 video probing, extras and missing episodes, audiobook/podcast/lyrics metadata, metadata editor; private reconnecting event socket, per-profile progress with newest-wins sync, resume on launch, presigned-link renewal; one scrub bar, UI audit fixes, first-run setup | Makes what's already built correct and pleasant day to day (right names, right progress per person, nothing lost on relaunch) while Part B hardware testing waits. Brief: [`docs/PHASE_6.md`](./PHASE_6.md). |
| **Phase 7** | Finish and verify the roadmap | Playback and encoding, configuration, server recovery, identification, media workflows, device control and native clients | [Track each remaining gap and its next test](./PHASE_7.md), including earlier phases' hardware checks. |

### Phase 1 — V1: Daily-Driver `Watch` Platform, Encrypted S3 & Desktop Daemon
**Goal:** Ship a complete, rock-solid Jellyfin/Plex replacement for **Movies & TV Shows** with the full production architectural spine (real Postgres, multi-user RBAC, Libraries/Sources, encrypted S3 direct streaming, "Import All", Desktop Tray Daemon, and optional 1:1 Relay).

- **1A — Core Spine & Storage/Crypto Foundation:**
  - Cargo + pnpm workspaces, OpenAPI -> TypeScript codegen.
  - `prism-db`: real PostgreSQL schema/migrations + managed embedded PostgreSQL subprocess default + external `DATABASE_URL` support.
  - Multi-user Auth (Argon2id, JWT + rotating refresh tokens) & RBAC (Admin/Member, per-library `read` / `read_write`).
  - Libraries & Sources CRUD (raw local folders, S3, multi-prefix buckets, overlapping sources/libraries).
  - `PrismCrypt v1` (per-file AES-256-GCM random-access encryption for S3) + S3 Presigned `GET` & Multipart `PUT` URLs.
- **1B — Ingestion ("Import All" + Passive Scan) & `Watch` Pipeline:**
  - Fast passive folder discovery -> immediate filename playback in **`Pending / Uncategorized`** (zero file moving).
  - Active **"Import All"** wizard: pre-upload identification -> warning & visual cover-art TMDB search modal for unidentified files -> per-file key storage -> parallel resumable encrypted upload to S3 (or local/remote worker source).
  - Movie & TV Show scanner (`ffprobe`, OpenSubtitles hash, admin-configured TMDB API key, `.nfo`, artwork, trickplay).
  - `prism-transcode`: Decision engine prioritizing **Direct S3 Encrypted Play** (presigned URL + per-file key + client-side decryption) -> Worker Direct Play -> Worker Remux -> Worker Adaptive HLS fMP4 Transcode (HW accel + software fallback).
- **1C — V1 Client Experience (`Watch`, Desktop Daemon & 1:1 Relay):**
  - Netflix-style **`Watch` Tab** (Movies & TV Shows, Continue Watching, Up Next, video player with trickplay & ASS/SRT/VTT subtitles, cross-device progress sync). `Listen` and `Read` tabs present as clean placeholders/file-preview stubs until Phase 2.
  - **Web Client** (embedded in worker) + **Desktop App (Tauri v2)** with start-with-system tray worker daemon & native loopback S3 decryptor.
  - **Simple 1:1 `prism-relay`** (Docker image + standalone binary) with client linkage-key forwarding.
- **Phase 1 Done Criteria:**
  - Zero-config Desktop or Docker Worker boots with embedded Postgres, connects to local folders + an encrypted S3 bucket, and streams Movies & TV Shows directly from S3 (decrypted client-side, verified 0 media bytes proxied through worker) OR transcoded via worker when needed.
  - "Import All" identifies a batch of movies/episodes before upload, pauses on an intentionally misnamed file for visual TMDB search selection, and completes resumable encrypted upload to S3.
  - Remote playback works both directly over LAN/internet and optionally through a self-hosted 1:1 `prism-relay` Docker container.

### Phase 2 — Full Multi-Media Platform (`Listen`, `Read`, Video Podcasts & Mobile App)
**Goal:** Complete all 6 content types end-to-end across Web, Desktop, and Mobile so Prism unifies your entire owned media library.

- **2A — `Listen` Tab & Owned Podcasts:**
  - Pure-Rust `lofty`/`symphonia` scanner + MusicBrainz/Cover Art Archive (Music) + OpenLibrary/Audnexus (Audiobooks).
  - Single-file (`M4B`/chaptered) & multi-file folder Audiobooks; stored Video & Audio-Only Podcasts (routing video podcasts to `Watch` and audio-only podcasts to `Listen`).
  - Music/Audio-player style **`Listen` Tab** + persistent mini-player (gapless music queue, audiobook chapters/speed/sleep timer, seamless video-podcast background audio).
- **2B — `Read` Tab (EPUB & PDF E-Reader):**
  - Pure-Rust EPUB 2/3 & PDF scanner/cover extractor + OpenLibrary/Calibre `.opf` metadata + DRM detection.
  - E-reader style **`Read` Tab** with `foliate-js` (EPUB) and progressive byte-range `pdf.js` (PDF) — both working directly against encrypted S3 via client-side range decryption! Typography/theme controls, TOC, in-book search, CFI/page progress sync.
- **2C — Unified Mixed-Media "Import All" & Mobile App (Capacitor):**
  - Upgrade "Import All" to identify mixed folders containing all 6 content types in one batch (with unified cover-art search across TMDB, MusicBrainz, and OpenLibrary).
  - **Mobile App (Capacitor iOS & Android):** Native background audio & lock-screen controls (15s/30s audiobook/podcast skip), native AVPlayer/ExoPlayer video with native loopback S3 decryptor, local decrypted offline cache vault, and background resumable uploads.
- **Phase 2 Done Criteria:**
  - Every one of the 6 content types (Movies, TV, Music, Audiobooks, Video & Audio Podcasts, EPUB & PDF) is ingestible via both "Import All" and passive scanning, encrypted on S3 with direct client decryption, and playable/readable across Web, Desktop, and iOS/Android.

### Phase 3 — Social, Rich UX & Power-User Polish
**Goal:** Elevate daily usability with signature delight features that surpass Jellyfin and Plex.

- **Watch Together (Synchronized Group Streaming):**
  - Create/join Watch Party rooms among users on a Worker for Movies, TV Shows, and Video Podcasts.
  - WebSocket sync engine with **coordinated buffer barriers** (pauses/waits until all members have buffered before starting or resuming after a seek), synchronized play/pause/seek, smooth drift correction (<300 ms playback-rate nudge instead of jarring re-seeks), host vs open controls, and optional lightweight overlay chat/reactions.
- **Music & Audio Polish:**
  - Custom & rule-based **Smart Playlists**, collaborative/shared playlists among worker users, synced `.lrc` lyrics view, ReplayGain / EBU R128 loudness normalization, listening history & stats.
- **Reader & Audiobook Polish:**
  - Cross-device **Highlights, Bookmarks & Notes** (with Markdown export), custom bookshelves & reading goals, series progress tracking.
- **Watch & Identification Polish:**
  - Automatic **Intro & Credits Skip** detection (chapter markers + audio-fingerprint comparison across season episodes).
  - Custom Collections / Box Sets, multi-version switcher UI, parental/kids profiles (rating limits + bitrate caps).
  - Opt-in **AcoustID audio fingerprinting** & **video keyframe perceptual hashing** for stubborn untagged/unidentified files on passive drives.
- **Phase 3 Done Criteria:**
  - Two+ users stream a movie together in a Watch Party with automatic buffer gating and stay synchronized within 300 ms across seeks and pauses; playlists, highlights/notes, and intro-skip operate reliably across Web, Desktop, and Mobile.

### Phase 4 — Living Room, Native Codecs & Ecosystem (Post-V1 Horizon)
**Goal:** Expand Prism onto TVs, cars, and enthusiast hardware.

- **TV & Casting:** Dedicated Apple TV / Android TV clients + Chromecast & AirPlay casting from Mobile/Web/Desktop.
- **Optional Native Desktop Playback Engine:** Pluggable `libmpv` renderer toggle in Tauri for zero-transcode HEVC/AV1/Dolby TrueHD/MKV direct play on desktop.
- **Smart Offline Auto-Sync & Car Integration:** "Keep next 3 unwatched episodes / current audiobook synced offline" rules; CarPlay & Android Auto for `Listen`.
- **Additional Formats & Ops:** Comic archives (`CBZ`/`CBR`) in `Read`, Prometheus metrics, and `prism-cli` backup/key-escrow tooling.

### Phase 5 — Refinements Before Hardware Testing
**Goal:** Finish everything that can be built and tested without TVs, receivers or cars, so hardware testing covers the finished product.

- **Casting & Cars:** A custom Cast receiver that decrypts PrismCrypt on the device (configurable app ID, Default Media Receiver until one is set), AirPlay from `Listen` with the native route picker, and native car playback that works with the app closed.
- **Offline & Desktop:** Background offline sync on phones (WorkManager, BGTaskScheduler); sidecar subtitles, track switching, speed and volume in the `libmpv` engine.
- **Polish & Features:** Performance and UX fixes from a full audit; search across every tab, seek-bar previews, Up Next, per-book speed and skip silence. Brief: [`docs/PHASE_5.md`](./PHASE_5.md).

### Phase 6 — Identification, Sync & UI Polish
**Goal:** Every file gets the right name, every person's progress follows them and only them, and the apps come back where you left them.

- **Identification:** A scored benchmark of real-world paths; multi-episode, anime, date-based and season-folder names; multi-part movies; S3 video probed at identification; extras on their movie or show; missing episodes; Audnexus, iTunes podcast search and LRCLIB lyrics; a metadata editor with locks and Pending bulk actions.
- **Sync:** Events filtered by user, profile and library, with reconnect; progress, ratings and per-item preferences per profile; newest-wins progress with offline replay; resume on launch; presigned-link renewal.
- **UI:** One scrub bar for audio, video and mpv; fixes from a fresh screenshot audit; first-run setup. Brief: [`docs/PHASE_6.md`](./PHASE_6.md).
- **Status:** Cycles 0–10 are built. In the identification benchmark, wrong answers fell from 49 to 31 with a TMDB key and from 64 to 33 without one, and files left in Pending fell from 91 / 77 to 7. Remote control across devices is deferred ([`PHASE_6.md` §4](./PHASE_6.md#4-deferred)).

---

## 11. Testing Strategy

### 11.1 Unit & Property-Based Testing (Rust)
- **`prism-crypto`:** `proptest` round-trip & arbitrary random byte-range seek tests for `PrismCrypt v1` AES-256-GCM (0 B, 1 B, chunk boundaries ±1, multi-MB); tamper/reorder/truncation rejection; relay linkage-key HMAC verification.
- **`prism-storage`:** Conformance suite across `LocalFsDriver`, `S3Driver` (presigned GET & multipart PUT), and `EncryptedS3Driver`; path-traversal & symlink-escape fuzzing.
- **`prism-media`:** Golden-file tests for mixed-drive classification, Movie/TV/Music/Audiobook/Podcast/EPUB/PDF parsers, OpenSubtitles 64 KiB hash, pre-upload identification matching, and zero-file-movement invariants.
- **`prism-relay`:** 1:1 worker auth, unlinked client rejection, reconnect recovery, zero-plaintext verification.

### 11.2 Integration Testing
- **PostgreSQL Parity Matrix:** Run the full `prism-db` integration suite against BOTH the **managed embedded Postgres subprocess** AND a standard **PostgreSQL Docker container**.
- **Encrypted S3 Direct-Streaming Harness (MinIO):** Upload encrypted media via presigned multipart -> request playback session -> fetch aligned ciphertext ranges directly from MinIO using presigned URL + returned per-file key -> decrypt client-side -> verify bit-exact match with original file and assert **zero media bytes passed through the Worker**.
- **Relay & Watch Together Harness:** Ephemeral `prism-worker` + `prism-relay` E2E test; multi-client WebSocket Watch Party test simulating slow-client buffering barrier and synchronized seek recovery.

### 11.3 Frontend & E2E Testing
- **TypeScript Unit/Component:** Vitest + React Testing Library for WebCrypto `PrismCrypt v1` chunk decryptor, "Import All" state machine, resumable upload queue, and Watch Party sync reducer.
- **Web E2E (Playwright):** Live `prism-worker` + MinIO seeded with synthetic fixtures (`tests/fixtures/`) covering login, "Import All" (auto-match + manual cover-art match + encrypted S3 upload), passive scan -> Pending Processing -> Watch/Listen/Read playback, and admin user/library permissions.
- **Desktop & Mobile QA:** Tauri smoke tests (autostart tray daemon, embedded Postgres clean shutdown, close-to-tray stream continuity, loopback S3 decryptor); iOS & Android device checklist (locked-screen audio, native loopback S3 decryptor, offline decrypted cache in airplane mode, background uploads).

---

## 12. Risks & Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| **Browser Direct Decryption for `<video>` / `<audio>`** | Standard `<video src="...">` cannot decrypt `PrismCrypt v1` chunks natively from a raw S3 presigned URL. | Use **AES-256-GCM** (hardware-accelerated in WebCrypto `crypto.subtle` and native Rust/Swift/Kotlin). Desktop (Tauri) and Mobile (Capacitor) use a lightweight **local loopback HTTP proxy (`127.0.0.1`)** so `<video>`, AVPlayer, and ExoPlayer stream decrypted `206 Partial Content` seamlessly; Web uses a ServiceWorker range decryptor with automatic Worker-decrypt fallback if ServiceWorkers are unavailable. |
| **S3 CORS & Presigned URL Expiry Mid-Playback** | Browsers block direct S3 ranged `GET`s without bucket CORS; long movies or paused sessions can outlive a presigned URL TTL. | Ship one-click CORS validator + copyable CORS JSON in Admin UI; auto-renew presigned URLs transparently via `POST /playback/session/{id}/renew` before expiry; fall back cleanly to worker streaming if direct S3 fetch fails. |
| **Embedded Postgres Subprocess Lifecycle on Desktop** | Ungraceful OS shutdowns, port conflicts, or antivirus flags on bundled `postgres` binaries can break desktop startup. | Bind to a private Unix socket (or dynamically chosen loopback port), run `pg_ctl` graceful shutdown hooks on tray quit/OS signals, leverage PostgreSQL WAL crash recovery automatically on unclean restarts, and sign bundled binaries cleanly in Tauri installers. |
| **Client-Side Key Caching & Security** | Caching per-file encryption keys on client devices improves re-download UX but must not leak keys across users or revoked accounts. | Scope cached keys to the authenticated user session inside OS Keychain/Keystore (or encrypted IndexedDB), wipe cached keys + offline decrypted files on logout/account revocation, and never expose the Worker KEK or other files' keys. |
| **FFmpeg Bundling & Licensing (LGPL/GPL)** | Statically linking GPL codecs creates distribution issues; missing `ffmpeg` breaks desktop transcoding. | Invoke `ffmpeg`/`ffprobe` strictly as external/sidecar processes; ship clean LGPL/HW-accel builds or guided download on desktop. |
| **Watch Party Drift Across Heterogeneous Clients** | Network jitter and different client decode buffers cause users to drift out of sync during Watch Together. | Use server-timestamped monotonic clocks, coordinated buffer-ready gates on start/seek, and gentle ±3–5% playback-rate nudging for small drifts (<1.5s) before ever triggering a hard seek. |
| **iOS/Android Background Execution** | Mobile OSes suspend WebView JS in the background, breaking audio playback and large uploads. | Delegate background audio to native `AVAudioSession`/`MediaSessionService` and background chunked uploads to native `URLSession`/`WorkManager` Capacitor plugins. |
