# Prism — Full Implementation Plan

> **Status:** Architecture & Implementation Blueprint (Pre-Implementation)
> **Scope:** Federated, self-hosted media platform replacing Jellyfin/Plex across Movies, TV Shows, Music, Audiobooks, Podcasts (Video & Audio), and Ebooks (EPUB & PDF).

---

## Table of Contents

1. [Vision, Core Principles & Scope](#1-vision-core-principles--scope)
2. [Overall Architecture](#2-overall-architecture)
3. [Repository, Crate & Package Layout](#3-repository-crate--package-layout)
4. [Data Model](#4-data-model)
5. [APIs & Protocols (Clients, Workers, Relays)](#5-apis--protocols-clients-workers-relays)
6. [Authentication, Permissions & Cross-Worker Sharing](#6-authentication-permissions--cross-worker-sharing)
7. [Storage Layer, Encryption & Direct Uploads](#7-storage-layer-encryption--direct-uploads)
8. [Media Handling Per Content Type](#8-media-handling-per-content-type)
9. [Client Applications (Web, Desktop, Mobile)](#9-client-applications-web-desktop-mobile)
10. [Phased Milestones & Done Criteria](#10-phased-milestones--done-criteria)
11. [Testing Strategy](#11-testing-strategy)
12. [Open Questions & Risks](#12-open-questions--risks)

---

## 1. Vision, Core Principles & Scope

Prism is a self-hosted, worker-first media server and multi-platform player/reader ecosystem designed around clean primitives rather than monolithic server assumptions.

### Core Design Principles
1. **Pure-Rust Backend Everywhere:** The worker runtime, management API, storage/encryption engines, federation engine, and NAT-traversal relay are all pure Rust — delivering single-binary deployment, predictable low idle memory (crucial for an always-on desktop tray daemon), memory safety, and fearless concurrency.
2. **Libraries = Lists of Sources:** A **Worker** manages multiple **Libraries**; each **Library** aggregates an ordered list of **Sources** (local folders, S3 prefixes, encrypted S3 prefixes, or shared remote-worker sources). Sources are reusable across libraries, and multiple sources or libraries may point at overlapping or identical folders/prefixes without corrupting catalog state.
3. **Worker-Scoped Identity + Peer Federation:** There is no mandatory central SaaS account. Users authenticate directly to a Worker. Workers establish cryptographic peer trust to share library/source access (`read_only` or `read_write`) with other Workers.
4. **Zero-Knowledge Relay & Storage Encryption:** Remote access through `prism-relay` uses end-to-end TLS/cryptographic tunneling so the relay cannot inspect credentials, metadata, or media payloads. Encrypted S3 sources support O(1) random-access byte-range decryption so seeking in 4K video or opening large PDFs requires no full-file download.
5. **First-Class Multi-Format Support:** Movies, TV Shows, Music, Audiobooks, Video & Audio Podcasts, and EPUB/PDF Ebooks are first-class citizens with native scanning, metadata, playback/reading engines, and cross-device progress sync.
6. **Direct-to-Source Uploads:** Clients can upload media directly into any writable source — local drive, encrypted S3 bucket, or another computer's drive exposed via a `read_write` cross-worker share — with resumable chunked transfers.

### Initial Non-Goals (Post-v1 Candidates)
- Live TV / IPTV / DVR tuners
- Photo/video gallery & face recognition (Immich territory)
- Comic archives (CBZ/CBR) and manga reader (planned extension of Ebooks later)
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

    subgraph RelayLayer["Optional NAT Traversal Layer (Pure Rust)"]
        Relay["prism-relay (QUIC Tunnel + SNI TLS Passthrough)"]
    end

    subgraph HomeNode["Worker A (Standalone Server or Desktop Daemon)"]
        WA_API["HTTP/3 & HTTPS API + WS (Client, Management, Peer)"]
        WA_Core["Scanner / Metadata / Transcoder / Jobs"]
        WA_DB[("SQLite (WAL + FTS5)")]
        WA_Local[("Local FS Sources")]
        WA_S3[("S3 / Encrypted S3 Sources")]
        WA_API --- WA_Core
        WA_Core --- WA_DB
        WA_Core --- WA_Local
        WA_Core --- WA_S3
    end

    subgraph PeerNode["Worker B (Friend / Remote PC / NAS)"]
        WB_API["HTTP/3 & HTTPS API + WS (Client, Management, Peer)"]
        WB_Core["Scanner / Metadata / Transcoder / Jobs"]
        WB_DB[("SQLite (WAL + FTS5)")]
        WB_Local[("Local Drive Sources")]
        WB_API --- WB_Core
        WB_Core --- WB_DB
        WB_Core --- WB_Local
    end

    Web -->|Direct HTTPS or SNI via Relay| WA_API
    Desktop -->|Local IPC / HTTPS / QUIC| WA_API
    Mobile -->|HTTPS / QUIC| WA_API

    Web -.->|NAT Traversal| Relay
    Mobile -.->|NAT Traversal| Relay
    Desktop -.->|NAT Traversal| Relay

    WA_API <-->|Outbound Persistent QUIC Tunnel| Relay
    WB_API <-->|Outbound Persistent QUIC Tunnel| Relay

    WA_API <-->|Peer Federation: mTLS / Ed25519 Direct or via Relay| WB_API
```

### 2.2 Core Components

| Component | Runtime / Packaging | Role |
|---|---|---|
| **Prism Worker (`prism-worker`)** | Standalone Rust binary (Linux/macOS/Windows, Docker, systemd) **or** supervised sidecar daemon inside the Desktop App | Owns local SQLite catalog, authentication, libraries, sources, scanning, metadata enrichment, transcoding/packaging, streaming, upload sessions, podcast polling, and peer federation. |
| **Prism Relay (`prism-relay`)** | Standalone Rust binary (VPS / public endpoint; self-hostable or community-hosted) | Zero-knowledge rendezvous and tunnel forwarder. Workers maintain outbound persistent QUIC (or TLS/WSS fallback) tunnels to one or more relays. Supports SNI-based TLS passthrough for browsers and raw E2EE stream forwarding for native clients & worker-to-worker links. |
| **Prism Web Client** | Vite + React + TypeScript + shadcn/ui static bundle | Served directly from any Worker (embedded via `rust-embed`) or hosted at a static domain where users point to any Worker address. Full player, reader, library admin, share management, and uploader. |
| **Prism Desktop App** | Tauri v2 wrapping the shared web bundle + Rust host | Native desktop media player/reader **plus** optional start-with-system background daemon & system tray controller hosting a local `prism-worker`. Closing the UI window keeps the background worker running with minimal RAM (~15–30 MB idle). |
| **Prism Mobile App** | Capacitor wrapping the shared web bundle + iOS/Android native plugins | Mobile player/reader with native background audio, lock-screen controls, native HLS/AVPlayer/ExoPlayer video, offline downloads, and background chunked uploads. |

### 2.3 Request & Data Path Modes

1. **Local / LAN Direct:** Desktop/mobile discovers local workers via mDNS (`_prism._tcp.local`) or connects directly via LAN IP/hostname.
2. **Public Direct:** Worker with a public IP/domain serves HTTPS (HTTP/1.1, HTTP/2, HTTP/3) directly using user-provided certs or automatic ACME (`instant-acme`).
3. **Relay-Tunneled (Zero-Knowledge):** Worker behind CGNAT/firewall dials out to `prism-relay`.
   - **Browser traffic:** Client connects to `https://<worker-slug>.relay.example.com`. `prism-relay` inspects only the TLS ClientHello SNI, routes raw TLS bytes over the worker's outbound tunnel, and the **Worker terminates TLS directly** with its own certificate. Native `<video>`, `<audio>`, HLS, and Range requests work without custom JS proxies, and the relay never sees plaintext.
   - **Native / Worker-to-Worker traffic:** Connects via QUIC/TLS directly if hole-punched, or tunnels E2EE streams through `prism-relay` pinned to the peer's Ed25519 `WorkerId`.
4. **Cross-Worker Data Access (Worker B -> Worker A):**
   - **Proxied Mode (Default / Guaranteed):** Client talks to Worker B; Worker B reads/transcodes/writes against Worker A over the authenticated peer tunnel. Works even when Worker A is behind strict NAT or low-CPU hardware, and lets Worker B cache hot metadata/chunks.
   - **Delegated Direct Mode (Optimization):** When both client and Worker A are mutually reachable (e.g., same LAN or via Worker A's relay), Worker B requests a short-lived scoped **Transfer Ticket** from Worker A and returns a direct stream/upload URL to the client, avoiding double-hop bandwidth.

---

## 3. Repository, Crate & Package Layout

Single monorepo combining a Cargo workspace (backend + Tauri host) and a pnpm workspace (shared UI, player/reader engines, web, desktop, mobile).

```text
Prism/
├── Cargo.toml                        # Rust workspace manifest
├── Cargo.lock
├── package.json                      # pnpm workspace root scripts
├── pnpm-workspace.yaml
├── docs/
│   ├── PLAN.md                       # This architecture & implementation plan
│   ├── PROTOCOL.md                   # Wire specs (generated/maintained alongside prism-protocol)
│   └── CRYPTO.md                     # PrismCrypt v1 & Federation security specification
│
├── crates/
│   ├── prism-core/                   # Domain IDs, models, config types, error enums, content types
│   ├── prism-crypto/                 # Ed25519 worker identity, capability tokens, Argon2id,
│   │                                 # PrismCrypt v1 chunked AEAD, AES-SIV path encryption, keyring
│   ├── prism-storage/                # StorageDriver trait + LocalFs, S3, Encrypted<D>, RemoteWorker,
│   │                                 # path canonicalization, resumable multipart/staging abstractions
│   ├── prism-db/                     # sqlx SQLite pool (WAL, FTS5), migrations, repositories
│   ├── prism-protocol/               # REST/WS/Peer/Relay DTOs, utoipa OpenAPI generator,
│   │                                 # error codes, event payloads
│   ├── prism-media/                  # Scanners, filename/tag parsers (lofty, symphonia, epub, pdf),
│   │                                 # ffprobe integration, metadata providers (TMDB, MusicBrainz,
│   │                                 # OpenLibrary, RSS/Podcast 2.0, NFO/OPF), artwork & trickplay
│   ├── prism-transcode/              # FFmpeg runner, HW accel probing (VideoToolbox/NVENC/VAAPI/
│   │                                 # QSV/AMF), DirectPlay/Remux/Transcode decision engine,
│   │                                 # HLS fMP4 segmenter, session lifecycle & cache eviction
│   ├── prism-federation/             # Peer trust store, invite exchange, Ed25519 request signing,
│   │                                 # share grant policy engine, catalog delta sync, ticket broker
│   ├── prism-worker-lib/             # Composable Axum server (Client, Admin, Peer APIs), auth,
│   │                                 # upload manager, job scheduler, relay client, embedded web UI
│   ├── prism-worker/                 # Standalone worker CLI binary (config, daemonize, bootstrap)
│   ├── prism-relay/                  # Standalone pure-Rust QUIC + SNI TLS passthrough relay server
│   └── prism-cli/                    # Ops/admin CLI (key backup, offline scan, DB inspect, bench)
│
├── packages/
│   ├── api-client/                   # Auto-generated TS types from prism-protocol OpenAPI +
│   │                                 # typed HTTP/WS client, auth refresh, chunked uploader
│   ├── ui/                           # Shared shadcn/ui components, Tailwind theme tokens,
│   │                                 # virtualized media grids, detail views, admin panels
│   └── player/                       # Media & reader engines + PlatformAdapter interface:
│                                     # - video/ (hls.js, libass WASM, trickplay, tracks)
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
`prism-protocol` annotates all Client & Admin API DTOs with `utoipa`. A build/CI step emits `openapi.json`, and `openapi-typescript` generates `packages/api-client/src/generated.ts`. This guarantees zero API drift between the pure-Rust backend and the TypeScript web/desktop/mobile apps.

---

## 4. Data Model

### 4.1 Core Architectural Insight: Separating Physical Sources from Logical Libraries

Because **a Library lists multiple Sources**, **Libraries can share Sources**, and **two Sources or Libraries can point at the exact same folder or S3 prefix**, the data model strictly separates three layers:

1. **Storage Layer (`storage_connections`, `encryption_profiles`, `sources`, `source_objects`):** Represents physical storage locations, credentials, encryption profiles, and discovered files/blobs keyed by `(source_id, relative_path)`.
2. **Logical Catalog Layer (`libraries`, `library_sources`, `media_items`, type-specific detail tables, `media_files`):** Represents how a specific Library interprets objects from its attached Sources into movies, episodes, tracks, audiobooks, podcast episodes, or ebooks.
3. **Deduplicated Artifact Cache (`content_artifacts`):** Keyed by content fingerprint (`blake3` sample/full hash + size) so thumbnails, `ffprobe` stream info, audio waveforms, and trickplay sprites are computed once even if three libraries point at the same underlying folder/prefix.

This guarantees:
- Two libraries attached to the exact same folder/prefix maintain independent metadata overrides, visibility permissions, collections, and watch/read states.
- Removing a library detaches `library_sources` without deleting files or affecting other libraries sharing the same source.
- A single logical TV Series or Music Artist inside one Library seamlessly merges episodes/albums stored across multiple heterogeneous sources (e.g., local NVMe + encrypted S3 + a friend's shared worker source).

### 4.2 Entity Relationship Overview

```mermaid
erDiagram
    WORKER_IDENTITY ||--o{ USERS : authenticates
    WORKER_IDENTITY ||--o{ STORAGE_CONNECTIONS : configures
    WORKER_IDENTITY ||--o{ ENCRYPTION_PROFILES : wraps
    WORKER_IDENTITY ||--o{ SOURCES : owns
    WORKER_IDENTITY ||--o{ LIBRARIES : manages
    WORKER_IDENTITY ||--o{ PEER_WORKERS : trusts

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

### 4.3 Relational Schema Specification (SQLite WAL + FTS5)

All primary keys use **ULID/UUIDv7** (`TEXT`) for k-sortable, globally unique, federation-safe IDs. Timestamps are UTC RFC3339 / Unix milliseconds (`INTEGER`).

#### Worker Identity & Configuration
- **`worker_config`** (singleton row):
  - `worker_id` (`TEXT PK`, multibase Ed25519 public key fingerprint, e.g. `wk_...`)
  - `display_name`, `public_key_ed25519`, `encrypted_private_key`, `relay_endpoints_json`, `direct_endpoints_json`, `transcode_settings_json`, `created_at`

#### Users, Sessions & Permissions
- **`users`**:
  - `id`, `username` (unique, case-insensitive), `display_name`, `password_hash` (Argon2id), `role` (`owner` | `admin` | `member` | `guest`), `is_disabled`, `max_bitrate_bps` (nullable), `content_rating_limit` (nullable), `preferences_json`, `created_at`, `updated_at`
- **`sessions`**:
  - `id`, `user_id`, `refresh_token_hash`, `device_id`, `device_name`, `platform` (`web` | `desktop` | `ios` | `android`), `ip_addr`, `expires_at`, `revoked_at`, `last_seen_at`
- **`api_keys`**:
  - `id`, `user_id`, `name`, `key_prefix`, `key_hash`, `scopes_json`, `expires_at`, `last_used_at`
- **`user_library_permissions`**:
  - `(user_id, library_id)` PK, `can_read` (bool), `can_write` (bool — upload/edit metadata), `can_delete` (bool), `can_download` (bool), `can_share` (bool)
- **`user_source_permissions`** (optional fine-grained override per source):
  - `(user_id, source_id)` PK, `can_read`, `can_write`, `can_delete`, `quota_bytes` (nullable)

#### Storage, Encryption & Sources
- **`storage_connections`** (reusable credentials/endpoints so multiple sources can target different prefixes in the same S3 bucket cleanly):
  - `id`, `name`, `kind` (`local_fs` | `s3`), `endpoint_url` (nullable for AWS/local), `region`, `bucket`, `encrypted_credentials_blob` (access key / secret key wrapped by worker KEK), `path_style` (bool for MinIO/R2/etc.), `created_at`
- **`encryption_profiles`**:
  - `id`, `name`, `cipher_suite` (`xchacha20poly1305_v1` | `aes256gcm_v1`), `chunk_size_bytes` (default `65536`), `filename_mode` (`plaintext` | `aes_siv_segment`), `wrapped_dek_blob`, `kek_version`, `created_at`
- **`sources`**:
  - `id`, `name`, `driver_kind` (`local_fs` | `s3` | `remote_worker`), `storage_connection_id` (nullable), `encryption_profile_id` (nullable), `remote_share_in_id` (nullable), `remote_source_id` (nullable)
  - `root_path_or_prefix` (`TEXT` — normalized POSIX-style prefix or absolute local path)
  - `canonical_locator` (`TEXT` — deterministic normalized key like `local:/mnt/media` or `s3:https://s3.us-east-1.amazonaws.com/bucket/movies/` used strictly for advisory I/O coalescing & UI awareness; NOT unique so multiple sources can intentionally point at the same prefix!)
  - `access_mode` (`read_only` | `read_write`), `watch_enabled` (bool), `scan_interval_secs` (nullable), `last_scanned_at`, `status` (`online` | `degraded` | `offline`), `last_error`
- **`source_objects`** (physical inventory per source):
  - `id`, `source_id`, `relative_path` (`UNIQUE(source_id, relative_path)`), `size_bytes`, `etag_or_mtime`, `content_fingerprint` (fast BLAKE3 head+mid+tail+size hash for change detection & cache sharing), `mime_type`, `is_missing` (bool for transient offline grace period), `discovered_at`, `updated_at`

#### Libraries & Source Attachment
- **`libraries`**:
  - `id`, `name`, `content_type` (`movies` | `tv` | `music` | `audiobooks` | `podcasts` | `ebooks`), `description`, `default_upload_source_id` (nullable — default target when uploading into this library), `metadata_config_json` (preferred providers, language, `.nfo`/`.opf` priority), `scanner_config_json`, `is_remote_mirror` (bool), `remote_share_in_id` (nullable), `created_at`
- **`library_sources`** (core many-to-many join):
  - `(library_id, source_id)` PK, `priority` (`INTEGER` — ordering/tie-breaking), `include_globs_json` (optional per-library path filter when sharing a multi-type folder/prefix), `exclude_globs_json`, `allow_uploads` (bool), `added_at`

#### Media Items & Content-Type Extensions
- **`media_items`** (unified polymorphic base table enabling unified search, collections, permissions, and progress):
  - `id`, `library_id`, `parent_id` (nullable — e.g., Episode -> Season -> Series; Track -> Album -> Artist; Podcast Episode -> Podcast Show), `item_kind` (`movie` | `series` | `season` | `episode` | `artist` | `album` | `track` | `audiobook` | `podcast_show` | `podcast_episode` | `ebook`), `title`, `sort_title`, `original_title`, `overview`, `release_date`, `year`, `duration_ms` (nullable), `rating_community`, `content_rating`, `external_ids_json` (`tmdb`, `imdb`, `tvdb`, `musicbrainz`, `isbn`, `openlibrary`, `podcast_guid`), `metadata_locked` (bool), `remote_origin_item_id` (nullable, for federated metadata sync), `added_at`, `updated_at`
- **`media_items_fts`** (SQLite FTS5 virtual table indexing `title`, `original_title`, `overview`, people/authors/artists, genres, tags).
- **Type-Specific Extension Tables** (1:1 with `media_items.id`):
  - **`movie_details`**: `item_id PK`, `tagline`, `runtime_ms`, `collection_name`, `studio`, `trailer_url`
  - **`series_details`**: `item_id PK`, `status` (`continuing` | `ended`), `network`, `air_day`
  - **`season_details`**: `item_id PK`, `season_number`
  - **`episode_details`**: `item_id PK`, `season_number`, `episode_number`, `absolute_number`, `intro_start_ms`, `intro_end_ms`, `credits_start_ms`
  - **`artist_details`**: `item_id PK`, `country`, `biography`
  - **`album_details`**: `item_id PK`, `album_type` (`album` | `ep` | `single` | `compilation`), `label`, `disc_count`, `track_count`
  - **`track_details`**: `item_id PK`, `disc_number`, `track_number`, `bpm`, `replaygain_track_db`, `replaygain_album_db`, `lyrics_synced` (LRC text), `lyrics_plain`, `lossless` (bool)
  - **`audiobook_details`**: `item_id PK`, `subtitle`, `series_name`, `series_sequence`, `isbn`, `asin`, `publisher`, `language`, `chapters_json` (`[{index, title, start_ms, end_ms}]`)
  - **`podcast_show_details`**: `item_id PK`, `feed_url` (nullable for local-only), `author`, `language`, `explicit`, `auto_download_policy_json`, `retention_count`, `target_source_id` (where downloaded episodes are stored), `last_polled_at`, `feed_etag`, `feed_last_modified`
  - **`podcast_episode_details`**: `item_id PK`, `guid`, `media_kind` (`audio` | `video`), `enclosure_url`, `download_state` (`remote_only` | `downloading` | `downloaded` | `local_only` | `failed`), `published_at`, `episode_number`, `season_number`, `show_notes_html`, `chapters_json`, `transcript_url`
  - **`ebook_details`**: `item_id PK`, `format` (`epub` | `pdf`), `epub_version`, `is_fixed_layout` (bool), `has_drm` (bool), `page_count` (nullable), `word_count` (nullable), `series_name`, `series_sequence`, `isbn`, `publisher`, `language`, `toc_json`
- **Shared Relational Metadata Tables**:
  - **`people`** (`id`, `name`, `sort_name`, `external_ids_json`, `avatar_artifact_id`) & **`media_credits`** (`item_id`, `person_id`, `role`: `actor` | `director` | `writer` | `author` | `narrator` | `host` | `artist` | `album_artist`, `character_or_note`, `order_index`)
  - **`genres` / `tags`** & **`media_tags`**
  - **`media_files`** (links a logical `media_item` to one or more physical `source_objects` — supports multi-version movies, multi-file audiobooks, external subtitles, sidecar artwork):
    - `id`, `item_id`, `source_object_id`, `role` (`primary` | `version` | `audiobook_part` | `subtitle` | `artwork` | `sidecar`), `version_label` (e.g. `4K HDR Remux`), `part_index` (for multi-file audiobooks), `container`, `video_codec`, `audio_codec`, `width`, `height`, `hdr_format`, `bitrate_bps`, `sample_rate`, `bit_depth`, `channels`, `language`, `is_default`, `is_forced`, `is_sdh`, `probe_json`
  - **`content_artifacts`** (content-addressed cache for posters, backdrops, thumbnails, trickplay sprite sheets, audio waveforms):
    - `id`, `content_fingerprint`, `artifact_kind` (`poster` | `backdrop` | `thumb` | `trickplay` | `waveform`), `mime_type`, `width`, `height`, `cache_path`, `size_bytes`, `created_at`

#### User State, Collections & Annotations
- **`playback_progress`** (`(user_id, item_id)` PK):
  - `position_ms` (video/audio/audiobook/podcast), `ebook_locator` (EPUB CFI string or PDF page+offset JSON), `percent_complete` (`REAL`), `playback_rate` (`REAL`, e.g. `1.5`), `completed` (bool), `play_count`, `selected_audio_stream`, `selected_subtitle_stream`, `last_played_at`, `updated_at`
- **`annotations`** (bookmarks, highlights, notes for Ebooks & Audiobooks):
  - `id`, `user_id`, `item_id`, `kind` (`bookmark` | `highlight` | `note`), `locator` (EPUB CFI / PDF rect+page / audiobook `position_ms`), `quote_text`, `note_text`, `color`, `created_at`, `updated_at`
- **`collections` & `collection_items`** (user playlists, reading lists, watchlists, smart filter rules).

#### Cross-Worker Federation & Sharing
- **`peer_workers`**:
  - `worker_id PK`, `display_name`, `public_key_ed25519`, `endpoints_json` (direct + relay URLs), `trust_state` (`active` | `revoked`), `last_seen_at`, `created_at`
- **`share_grants_out`** (libraries THIS worker shares TO another worker):
  - `id`, `peer_worker_id` (nullable while invite unclaimed), `library_id`, `permission` (`read_only` | `read_write`), `allowed_source_ids_json` (nullable = all sources in library), `allow_transcode` (bool), `upload_quota_bytes` (nullable), `invite_token_hash` (nullable, burned on claim), `expires_at` (nullable), `revoked_at` (nullable), `created_by_user_id`, `created_at`
- **`share_grants_in`** (libraries ANOTHER worker shared WITH this worker):
  - `id`, `peer_worker_id`, `remote_share_id`, `remote_library_id`, `remote_library_name`, `content_type`, `permission` (`read_only` | `read_write`), `remote_sources_json`, `capability_token_encrypted`, `sync_cursor`, `status` (`active` | `revoked` | `unreachable`), `last_synced_at`

#### Uploads & Background Jobs
- **`upload_sessions`**:
  - `id`, `user_id`, `target_library_id` (nullable), `target_source_id`, `relative_path`, `total_size_bytes`, `received_bytes`, `chunk_size_bytes`, `expected_sha256` (nullable), `conflict_policy` (`reject` | `rename` | `overwrite`), `staging_handle` (local path, S3 multipart `upload_id`, or remote peer `upload_session_id`), `state` (`pending` | `uploading` | `finalizing` | `completed` | `aborted` | `failed`), `error_message`, `expires_at`, `created_at`
- **`jobs`**:
  - `id`, `job_type` (`scan_source` | `scan_library` | `enrich_metadata` | `generate_trickplay` | `poll_podcast` | `download_podcast_ep` | `sync_remote_share` | `cleanup_uploads`), `payload_json`, `state` (`queued` | `running` | `succeeded` | `failed`), `progress_pct`, `attempts`, `run_after`, `started_at`, `finished_at`, `error_message`

---

## 5. APIs & Protocols (Clients, Workers, Relays)

### 5.1 Client-to-Worker API (`/api/v1/*`)

Transport: HTTPS (HTTP/1.1, HTTP/2, HTTP/3 where available), JSON payloads for metadata/control, binary streaming with RFC 9110 `Range` support for media & files, WebSocket (`/api/v1/ws`) for real-time events.

| Domain | Endpoints | Notes |
|---|---|---|
| **Server Info & Auth** | `GET /api/v1/info`<br>`POST /api/v1/auth/login`<br>`POST /api/v1/auth/refresh`<br>`POST /api/v1/auth/logout`<br>`GET /api/v1/auth/me` | `info` returns `worker_id`, version, capabilities, auth methods (public). Login returns short-lived access JWT (15 min) + rotating refresh token (HttpOnly cookie on web or secure token in Tauri/Capacitor). |
| **Libraries & Browsing** | `GET /api/v1/libraries`<br>`GET /api/v1/libraries/{id}/items`<br>`GET /api/v1/items/{id}`<br>`GET /api/v1/items/{id}/children`<br>`GET /api/v1/search?q=...`<br>`GET /api/v1/home/continue` | Cursor-based pagination, sorting, filtering by genre/year/unplayed/source. `home/continue` aggregates Continue Watching, Up Next episodes, Recent Music, In-Progress Audiobooks/Ebooks, New Podcast Episodes. |
| **Playback & Streaming** | `POST /api/v1/playback/session`<br>`GET /api/v1/stream/{file_id}` (Byte-Range)<br>`GET /api/v1/transcode/{session_id}/master.m3u8`<br>`GET /api/v1/transcode/{session_id}/{variant}/{seg}.m4s`<br>`DELETE /api/v1/transcode/{session_id}`<br>`GET /api/v1/subtitles/{file_id}`<br>`GET /api/v1/artifacts/{artifact_id}` | `POST /playback/session` takes client codec capabilities + network/bitrate preference and returns the playback decision (`direct_play`, `direct_stream`, `transcode`) plus either a local URL or a **Delegated Direct Ticket URL** when streaming from a peer worker. |
| **Ebook Access** | `GET /api/v1/ebooks/{item_id}/file` (Byte-Range)<br>`GET /api/v1/ebooks/{item_id}/epub/manifest`<br>`GET /api/v1/ebooks/{item_id}/epub/resource/{*path}` | Byte-range supports progressive `pdf.js` loading and full offline download. Optional unzipped EPUB resource endpoint serves individual chapters/images without fetching the entire archive. |
| **Progress & Annotations** | `PUT /api/v1/progress/{item_id}`<br>`POST /api/v1/progress/batch`<br>`GET/POST/PATCH/DELETE /api/v1/items/{id}/annotations`<br>`GET/POST/PATCH/DELETE /api/v1/collections` | `progress/batch` enables offline mobile/desktop clients to flush queued playback/reading updates on reconnect with last-write-wins + max-progress conflict hints. |
| **Direct & Remote Uploads** | `POST /api/v1/uploads`<br>`HEAD /api/v1/uploads/{id}`<br>`PATCH /api/v1/uploads/{id}` (`Upload-Offset`, `Content-Digest: blake3=...`)<br>`POST /api/v1/uploads/{id}/complete`<br>`DELETE /api/v1/uploads/{id}` | Resumable chunked protocol (TUS-inspired). Works identically whether `target_source_id` is local disk, encrypted S3, or a remote worker's shared source. Supports returning a direct peer upload endpoint + scoped ticket when direct path is preferred. |
| **Podcast Subscriptions** | `POST /api/v1/libraries/{id}/podcasts/subscribe`<br>`POST /api/v1/podcasts/{show_id}/refresh`<br>`POST /api/v1/podcasts/episodes/{ep_id}/download` | Subscribe via RSS/Atom URL, search feeds, trigger immediate download to the library's target source. |
| **Real-Time Events (WS)** | `GET /api/v1/ws` (authenticated WebSocket) | Pushes `scan.progress`, `item.added`, `item.updated`, `upload.progress`, `transcode.status`, `progress.synced` (cross-device live sync), `peer.status`. |

### 5.2 Management / Admin API (`/api/v1/admin/*`)
Protected by `owner`/`admin` role (or scoped permissions):
- **Storage & Encryption:** CRUD `/admin/storage-connections`, CRUD `/admin/encryption-profiles` (key generation, test connection, KEK rotation — never exposes plaintext DEK over API).
- **Sources:** CRUD `/admin/sources`, `POST /admin/sources/{id}/test`, `POST /admin/sources/{id}/browse` (directory/prefix browser for picking folders in UI), `POST /admin/sources/{id}/scan`.
- **Libraries:** CRUD `/admin/libraries`, `PUT /admin/libraries/{id}/sources` (attach/detach/reorder sources + globs), `POST /admin/libraries/{id}/scan`.
- **Users & Permissions:** CRUD `/admin/users`, `PUT /admin/users/{id}/permissions`.
- **Federation & Sharing:** `POST /admin/shares/invites` (create invite), `GET /admin/shares/out`, `DELETE /admin/shares/out/{id}` (instant revoke), `POST /admin/shares/accept` (redeem invite from another worker), `GET /admin/shares/in`, `DELETE /admin/shares/in/{id}`.
- **System & Jobs:** `GET /admin/jobs`, `GET /admin/transcode/sessions`, `GET /admin/system/hwaccel`, `GET/PUT /admin/system/relay`.

### 5.3 Worker-to-Worker Federation Protocol (`/peer/v1/*`)

Every Worker exposes `/peer/v1/*` authenticated by **Ed25519 request signatures** (or mTLS using Worker Ed25519 certs over QUIC/HTTP2).

- **Authentication Header Scheme (HTTP/2 & HTTP/3 compatible):**
  - Every peer request carries:
    - `X-Prism-Peer-Id: <caller_worker_id>`
    - `X-Prism-Timestamp: <unix_ms>` (rejected if drift > 60s)
    - `X-Prism-Nonce: <random_16B_hex>` (replay cache window 120s)
    - `X-Prism-Grant: <share_id>`
    - `X-Prism-Signature: ed25519(<method>\n<path_and_query>\n<timestamp>\n<nonce>\n<body_blake3>)`
  - Receiver verifies signature against `peer_workers.public_key_ed25519` AND validates `share_grants_out` is active, unexpired, unrevoked, and authorizes the requested action (`read_only` vs `read_write`) and target `source_id`.

- **Peer Endpoints:**
  - `POST /peer/v1/handshake/claim`: Exchanges a one-time invite secret + caller's `worker_id`/public key/endpoints to establish mutual `peer_workers` trust and activate a `share_grants_out` record.
  - `GET /peer/v1/shares/{share_id}/manifest`: Returns shared library metadata, permission level (`read_only` | `read_write`), and list of exposed `source_id`s + capabilities.
  - `GET /peer/v1/shares/{share_id}/catalog/delta?cursor=...`: Incremental catalog sync (added/updated/deleted `media_items`, `media_files`, artwork artifact hashes) so the consuming worker doesn't need to re-probe remote media files over WAN.
  - `GET /peer/v1/shares/{share_id}/sources/{source_id}/objects?prefix=...`: Directory/object listing (used when consuming worker attaches a remote source directly into its own custom library).
  - `GET /peer/v1/shares/{share_id}/sources/{source_id}/blob/{*path}` (`Range` supported): Streams decrypted/raw object bytes from the owning worker's storage driver.
  - `GET /peer/v1/shares/{share_id}/artifacts/{artifact_id}`: Fetches cached posters/thumbnails/trickplay.
  - `POST /peer/v1/shares/{share_id}/sources/{source_id}/uploads` (+ `PATCH` / `POST .../complete` / `DELETE`): Proxied resumable chunked upload into the owning worker's writable source (enforces `read_write` grant + quota).
  - `POST /peer/v1/shares/{share_id}/tickets`: Issues a short-lived (e.g., 5–15 min) HMAC/Ed25519-signed **Delegated Transfer Ticket** scoped to a single blob read or upload session so a client can optionally transfer directly with the owning worker instead of double-hopping through its home worker.

### 5.4 Worker <-> Relay <-> Client Tunnel Protocol

`prism-relay` is a stateless-data, zero-knowledge pure-Rust forwarder built on `quinn` (QUIC) + `tokio` + `rustls`.

```mermaid
sequenceDiagram
    participant W as Worker (behind CGNAT)
    participant R as prism-relay (Public VPS)
    participant B as Browser / Client

    W->>R: Outbound QUIC (or WSS fallback) Control Connection
    W->>R: Register(worker_id, relay_auth_token, Ed25519_sig(nonce))
    R-->>W: Registered(assigned_sni: "<worker_id>.relay.example.com")

    Note over W: Worker obtains ACME TLS cert for assigned_sni (via DNS-01 or TLS-ALPN-01 forwarded by Relay)

    B->>R: TLS ClientHello (SNI: <worker_id>.relay.example.com)
    R->>W: Open Bi-Directional QUIC Stream (StreamHeader: TlsPassthrough)
    R-->>W: Forward raw encrypted TLS bytes blindly (bi-directional)
    B->>W: End-to-end TLS 1.3 handshake + HTTP/2 / HLS / Range / WS
    W-->>B: Encrypted media streams & API responses (relay never decrypts)
```

**Why SNI TLS Passthrough + QUIC Tunneling?**
1. **Zero-Knowledge:** `prism-relay` never holds the Worker's TLS private key and never decrypts client traffic — it only reads the cleartext TLS SNI header to pick which outbound worker tunnel to pipe bytes into.
2. **Native Browser Compatibility:** Browsers, `<video>`, `<audio>`, `hls.js`, and `pdf.js` speak standard HTTPS to `https://<worker-slug>.relay.example.com` with valid trusted certificates — no ServiceWorker crypto shims, no broken media range requests.
3. **Firewall Resilience:** If outbound UDP (QUIC) is blocked on a corporate/restrictive network, the Worker automatically falls back to an outbound TLS/TCP (HTTP/2 or WebSocket) control tunnel to port 443 on `prism-relay`.
4. **Direct Upgrade:** Native apps (Desktop/Mobile) and Worker-to-Worker peers exchange candidate addresses via the relay (ICE-lite / QUIC hole-punching) and upgrade to direct P2P/LAN whenever possible, keeping relay bandwidth costs minimal.

---

## 6. Authentication, Permissions & Cross-Worker Sharing

### 6.1 Worker-Scoped Authentication
1. **First-Run Bootstrap:**
   - Standalone worker prints a one-time setup token to stdout (or reads `PRISM_BOOTSTRAP_ADMIN_*` env vars) to create the initial `owner` account.
   - Desktop app automatically generates a local owner credential / loopback admin token during first launch so the user lands directly in a ready-to-use app without manual setup friction.
2. **Credential & Token Lifecycle:**
   - Passwords hashed with **Argon2id** (`argon2` crate, OWASP recommended memory/iteration params).
   - Access tokens: Ed25519-signed **JWT / PASETO** (15-minute TTL) carrying `sub` (`user_id`), `iss` (`worker_id`), `role`, `sid` (`session_id`).
   - Refresh tokens: 256-bit cryptographically random opaque tokens stored hashed (BLAKE3) in `sessions` with **refresh token rotation & reuse detection** (if a rotated token is replayed, the entire session family is revoked).
   - **Multi-Worker Clients:** Clients can stay logged into multiple Workers simultaneously (e.g., own home worker + family member's worker) or simply authenticate to their own home worker and consume federated libraries seamlessly through it.

### 6.2 Permission Model
Permissions evaluate hierarchically with **explicit deny / least privilege**:
- **`owner`**: Full control including worker identity/key management, relay config, and user deletion.
- **`admin`**: Manage storage connections, sources, libraries, users, jobs, and outbound/inbound shares.
- **`member`**: Access granted libraries per `user_library_permissions` (`can_read`, `can_write`, `can_download`, `can_delete`) and per-source overrides (`user_source_permissions`).
- **`guest`**: Read-only scoped to specific libraries, optional bitrate cap and content-rating ceiling (e.g., kids profile).

**Effective Write Check for Uploads:**
A user can upload to `(library_id, source_id)` **if and only if**:
1. User has `can_write` on `library_id` (or direct `can_write` on `source_id`) AND `library_sources.allow_uploads = true` (when uploading via library); AND
2. `source.access_mode == read_write`; AND
3. If `source.driver_kind == remote_worker`, the inbound share grant `share_grants_in.permission == read_write` AND the remote owning Worker independently verifies its `share_grants_out.permission == read_write` + quota!

### 6.3 Cross-Worker Sharing Flow

```mermaid
sequenceDiagram
    participant Alice as Alice (Worker A Admin)
    participant WA as Worker A (Owns Sources)
    participant Bob as Bob (Worker B Admin)
    participant WB as Worker B (Consumer)

    Alice->>WA: Create Share Grant (Library X, read_write, optional expiry/quota)
    WA-->>Alice: Invite Token (prism-share://v1/<base64(worker_a_id, pubkey, endpoints, share_id, one_time_secret)>)
    Alice-->>Bob: Sends Invite Token out-of-band (chat/QR)
    Bob->>WB: Accept Invite Token (choose mount mode: Mirror Library or Attach Sources)
    WB->>WA: POST /peer/v1/handshake/claim (worker_b_id, pubkey_b, secret, sig_b)
    WA->>WA: Verify & burn one_time_secret; bind share_id to worker_b_id
    WA-->>WB: HandshakeAck (grant_manifest, remote_sources, initial sync cursor)
    WB->>WB: Create remote_worker Source(s) + Linked Library; trigger catalog delta sync
    Note over WB: Bob's users now browse, stream, and (if read_write) upload to Worker A's sources!
```

**Security Properties:**
- **No Shared Passwords or Storage Keys:** Worker B never receives Worker A's S3 credentials, encryption keys, or user credentials.
- **No Transitive Re-Sharing by Default:** Worker B cannot re-share Worker A's library to Worker C without explicit delegation support (disabled in v1 to prevent uncontrolled privilege propagation).
- **Instant Revocation:** Alice revokes `share_grants_out` on Worker A -> every subsequent peer request and newly requested transfer ticket fails immediately with `403 ShareRevoked` (active short-lived tickets expire within minutes or are checked against an in-memory revocation set on Worker A).

---

## 7. Storage Layer, Encryption & Direct Uploads

### 7.1 Composable `StorageDriver` Trait (`prism-storage`)

```rust
#[async_trait]
pub trait StorageDriver: Send + Sync {
    async fn stat(&self, rel_path: &RelPath) -> Result<ObjectMeta, StorageError>;
    async fn list_prefix(&self, prefix: &RelPath) -> Result<BoxStream<'_, Result<ObjectMeta, StorageError>>, StorageError>;
    async fn read_range(&self, rel_path: &RelPath, range: Range<u64>) -> Result<ByteStream, StorageError>;
    async fn begin_upload(&self, rel_path: &RelPath, expected_size: Option<u64>) -> Result<UploadHandle, StorageError>;
    async fn write_upload_part(&self, handle: &UploadHandle, part_index: u32, offset: u64, data: Bytes) -> Result<PartReceipt, StorageError>;
    async fn complete_upload(&self, handle: &UploadHandle, parts: Vec<PartReceipt>) -> Result<ObjectMeta, StorageError>;
    async fn abort_upload(&self, handle: &UploadHandle) -> Result<(), StorageError>;
    async fn delete(&self, rel_path: &RelPath) -> Result<(), StorageError>;
    fn capabilities(&self) -> StorageCapabilities; // supports_watch, supports_write, supports_random_read
}
```

**Implementations & Composition:**
1. **`LocalFsDriver`**:
   - Enforces strict root jail (`RelPath` rejects `..`, NUL bytes, Windows drive prefixes; resolves symlinks with configurable `follow_symlinks = false` default and canonical prefix check).
   - Uses `notify` crate for real-time filesystem change events when `watch_enabled = true`.
   - Stages uploads in `<root>/.prism-tmp/<upload_id>` (or worker temp dir on same filesystem) and commits via atomic `rename`.
2. **`S3Driver`**:
   - Compatible with AWS S3, Cloudflare R2, Backblaze B2, MinIO, Wasabi, Ceph RGW (configurable custom endpoint, region, path-style vs virtual-host).
   - Maps `RelPath` cleanly under `source.root_path_or_prefix`, allowing multiple sources to target different prefixes (or the exact same prefix) in one bucket.
   - Uses S3 Multipart Upload (`CreateMultipartUpload` -> `UploadPart` -> `CompleteMultipartUpload`) with streaming buffers (5 MiB minimum part size handled automatically by coalescing incoming client chunks).
3. **`EncryptedStorageDriver<D: StorageDriver>`**:
   - Generic decorator wrapping **any** `StorageDriver` (primarily `S3Driver`, also works on `LocalFsDriver` for encrypted local vaults!).
   - Translates plaintext `read_range(start..end)` into exact aligned ciphertext `read_range` calls on `D`, decrypts and verifies Poly1305/GCM tags on the fly, and slices to exact requested bytes.
   - Encrypts incoming upload streams chunk-by-chunk in constant memory before writing parts to `D`.
4. **`RemoteWorkerDriver`**:
   - Wraps a `PeerClient` + `(peer_worker_id, share_id, remote_source_id)`.
   - Translates `stat`, `list_prefix`, `read_range`, and multipart uploads into authenticated `/peer/v1/*` requests to the owning Worker.

### 7.2 `PrismCrypt v1` — Random-Access Chunked AEAD Format

Designed so a 50 GB 4K movie or 300 MB PDF on encrypted S3 supports instant O(1) seeking without downloading preceding data.

- **Cipher Suite:** Default **XChaCha20-Poly1305** (`0x01`) with optional **AES-256-GCM** (`0x02`) selectable per `EncryptionProfile`.
- **Per-File Key Derivation:** `file_dek = HKDF-SHA256(ikm = profile_dek, salt = file_salt_32B, info = "prismcrypt-v1-file-key")`.
- **Binary Layout:**
  ```text
  +-------------------------------------------------------------------+
  | Header (64 bytes, authenticated as AAD for every chunk)           |
  |  [0..8]   Magic: "PRSMENC1"                                       |
  |  [8]      Version: 0x01                                           |
  |  [9]      CipherSuite: 0x01 (XChaCha20-Poly1305) | 0x02 (AES-GCM) |
  |  [10..14] ChunkPlaintextSize: u32 LE (default 65,536 bytes)       |
  |  [14..16] Flags / Reserved: u16 LE                                |
  |  [16..48] FileSalt: 32 random bytes (CSPRNG)                      |
  |  [48..64] HeaderMAC / KeyCheck: 16 bytes                          |
  +-------------------------------------------------------------------+
  | Chunk 0: Ciphertext (<= 65,536 B) || AuthTag (16 B)               |
  | Chunk 1: Ciphertext (<= 65,536 B) || AuthTag (16 B)               |
  | ...                                                               |
  | Chunk N: Ciphertext (<= 65,536 B) || AuthTag (16 B) [is_final=1]  |
  +-------------------------------------------------------------------+
  ```
- **Per-Chunk Nonce & AAD:**
  - `nonce = BLAKE3_derive(file_salt || chunk_index_u64_le)` truncated to 24 bytes (XChaCha20) or 12 bytes (AES-GCM — safe because every file has a unique 256-bit `file_dek` + `chunk_index` is strictly monotonic and unique within a file).
  - `AAD = header_bytes[0..64] || chunk_index_u64_le || is_final_u8` — prevents chunk reordering, cross-file splicing, header tampering, and silent truncation attacks.
- **O(1) Seek & Plaintext Size Math:**
  - Let $P = \text{chunk\_plaintext\_size}$ (65,536), $C = P + 16$ (ciphertext chunk stride), $H = 64$.
  - Given ciphertext file size $S_{enc}$, total chunks $K = \lceil (S_{enc} - H) / C \rceil$, plaintext size $S_{plain} = (S_{enc} - H) - 16K$ (computed in O(1) from `stat` without reading the file tail; empty 0-byte files emit a single 0-byte final chunk with a 16-byte tag so $S_{enc} = 80, K = 1, S_{plain} = 0$, authenticating emptiness against header-only truncation).
  - Plaintext range `[start, end)` maps to chunks `first = start / P` through `last = (end - 1) / P`, corresponding to ciphertext byte range `[H + first * C, min(S_enc, H + (last + 1) * C))`.
- **Filename / Path Encryption (`filename_mode`):**
  - `plaintext` (default): Object key preserves folder hierarchy with `.prismenc` suffix (easy S3 lifecycle/debugging).
  - `aes_siv_segment`: Each path segment is encrypted with **AES-256-SIV (RFC 5297)** derived from `profile_dek` + base64url encoding, hiding titles/folders from the S3 provider while preserving prefix directory listings.
- **Key Storage & Rotation:**
  - Worker KEK stored via OS Keychain (`keyring` on desktop), sealed passphrase-protected keystore (Argon2id), or injected secret file (`PRISM_MASTER_KEY_FILE` / env var on servers).
  - Profile DEKs are stored wrapped by the KEK in SQLite; rotating the KEK only re-wraps DEK metadata without touching S3 objects.

### 7.3 Resumable Direct-to-Source Uploads (Local, S3 & Remote Worker)

```mermaid
sequenceDiagram
    participant C as Client (Web/Desktop/Mobile)
    participant WB as User's Worker (Worker B)
    participant WA as Owning Worker (Worker A, Remote Drive)

    C->>WB: POST /api/v1/uploads {target_source_id, relative_path, total_size, sha256}
    WB->>WB: Validate user write perm & source access_mode
    alt Target source is Remote Worker (Proxied Mode)
        WB->>WA: POST /peer/v1/shares/{id}/sources/{sid}/uploads (Ed25519 signed)
        WA->>WA: Validate read_write grant + quota; open staging handle
        WA-->>WB: remote_upload_id
    end
    WB-->>C: {upload_id, chunk_size: 4MB, upload_url (or delegated direct URL)}

    loop Resumable Chunks (with BLAKE3 per-chunk digest)
        C->>WB: PATCH /api/v1/uploads/{upload_id} (Upload-Offset, bytes)
        WB->>WA: Stream-through chunk (zero full-file buffering on WB)
        WA-->>WB: Ack new offset
        WB-->>C: 204 No Content (Upload-Offset: updated)
    end

    C->>WB: POST /api/v1/uploads/{upload_id}/complete
    WB->>WA: Complete upload -> verify checksum -> atomic rename to target drive -> incremental scan
    WA-->>WB: ObjectMeta + new Item delta
    WB-->>C: 201 Created (source_object + library item)
```

- **Resilience:** On network interruption, client calls `HEAD /api/v1/uploads/{id}` to get the exact committed `Upload-Offset` and resumes seamlessly. Abandoned sessions are reaped after TTL (default 24h), aborting partial S3 multipart uploads and deleting local staging files.

### 7.4 Overlapping Sources & Deduplication Semantics
- **Two Sources on Different Prefixes of One S3 Bucket:** Share a single `storage_connections` record; each `Source` specifies its own `root_path_or_prefix` (e.g., `media/movies/` vs `media/music/`).
- **Two Libraries Sharing One Source:** Both rows in `library_sources` reference the same `source_id`. The physical scanner runs once on that `source_id`, updates `source_objects`, and then dispatches lightweight catalog-reconciliation jobs to every Library attached to that `source_id`.
- **Two Separate Sources Pointing at the Exact Same Folder/Prefix:** Allowed explicitly (e.g., Source 1 is `read_only` for general sharing, Source 2 is `read_write` for admin uploads, or two different configs). Each `Source` tracks its own `source_objects` rows; an advisory coordinator keyed by `canonical_locator` prevents simultaneous duplicate directory walks and shares `content_artifacts` (thumbnails, `ffprobe` output) via `content_fingerprint`.

---

## 8. Media Handling Per Content Type

### 8.1 Movies
- **Scanning & Grouping:** Regex + token parser extracts title, release year, edition tags (`Director's Cut`, `Extended`), quality/codec/HDR tags, and multi-version files inside the same folder. Detects sidecar subtitles (`.srt`, `.vtt`, `.ass`, `.ssa`, `.sup`) with language/forced/SDH suffix parsing, local artwork (`poster.*`, `fanart.*`, `backdrop.*`), and Kodi/Jellyfin-compatible `.nfo` files.
- **Media Probing:** Fast container header pass + `ffprobe` JSON inspection (video/audio/subtitle streams, HDR10/HDR10+/Dolby Vision profiles, chapters, color primaries). Cached by `content_fingerprint`.
- **Metadata Providers:** TMDB (primary), Fanart.tv (clearlogo/art), local `.nfo` override (configurable priority). Stores cast, directors, writers, collections/box sets, content ratings, trailers.
- **Artwork & Scrubbing:** Generates responsive WebP posters/backdrops and **trickplay sprite sheets + WebVTT** timeline thumbnails for smooth timeline scrubbing.
- **Playback & Transcoding Decision Engine (`prism-transcode`):**
  1. **Direct Play:** Container + codecs + subtitles supported -> HTTP Range stream straight from `StorageDriver` (even encrypted S3!).
  2. **Direct Stream (Remux):** Codecs supported, container incompatible (e.g., MKV -> fMP4 HLS) -> `ffmpeg -c copy` (<2% CPU).
  3. **Audio-Only Transcode:** Copy video stream, transcode incompatible surround audio (e.g., TrueHD/DTS-HD MA -> AAC/Opus).
  4. **Full Adaptive Transcode:** On-demand HLS with fMP4 segments (`.m4s`), dynamic bitrate ladder, HDR-to-SDR tonemapping (OpenCL/Vulkan/zscale) when client lacks HDR, hardware acceleration auto-probed in priority order: **VideoToolbox** (macOS), **NVENC** (NVIDIA), **QSV** (Intel), **VAAPI** (Linux), **AMF** (AMD), falling back to software `libx264`/`libsvtav1`.
  5. **Subtitles:** WebVTT/SRT rendered natively; ASS/SSA rendered client-side via `libass`/SubtitlesOctopus WASM (preserving anime styling without forcing video transcode!); image subtitles (PGS/VOBSUB) burned in only when client cannot render them natively.

### 8.2 TV Shows
- **Scanning & Hierarchy:** Supports `Show/Season 01/Show - S01E01 - Title.mkv`, multi-episode files (`S01E01-E02`), Specials (`Season 00`), daily/date-based (`2025-04-01`), and anime absolute numbering. Merges seasons/episodes across multiple Sources attached to the same TV Library into a single Series entity.
- **Metadata:** TMDB (primary) + optional TVDB/AniDB adapter + `.nfo` (`tvshow.nfo`, episode `.nfo`).
- **Playback Features:** "Up Next" / Next Episode binge overlay, per-series sticky audio & subtitle track preferences (e.g., Japanese audio + English subs remembered for the whole anime series), optional **Intro/Credits Skip** detection (chapter marker parsing first; background audio-fingerprint comparison across episodes in a season in a later milestone).

### 8.3 Music
- **Scanning & Tagging:** Pure-Rust metadata extraction via **`lofty`** (ID3v2, Vorbis Comments, FLAC, MP4/ALAC, Opus, WAV, WavPack) and **`symphonia`** for exact duration, sample rate, bit depth, and bitrate — zero `ffprobe` overhead for tens of thousands of tracks!
- **Hierarchy & Grouping:** `Album Artist -> Album (grouped by MusicBrainz Album ID or Album Artist + Album Title + Year, supporting multi-disc) -> Track`. Extracts embedded cover art + folder art (`cover.jpg`, `folder.png`), `.lrc` synced lyrics, and ReplayGain tags (with optional background EBU R128 loudness analysis).
- **Metadata:** Embedded tags as source of truth, enriched via **MusicBrainz** + **Cover Art Archive** (artist bios, images, release types).
- **Playback:** Gapless playback queue, lossless direct play (FLAC/ALAC/WAV), configurable cellular/bandwidth transcode to **Opus** (96–192 kbps) or AAC, loudness normalization, synced lyrics drawer, playlists & smart playlists (e.g., "Recently Added", "Most Played", "FLAC Only").

### 8.4 Audiobooks
- **Scanning & Layouts:** Supports BOTH:
  - **Single-file chaptered audiobooks:** `.m4b`, `.m4a`, `.mp3` (ID3 `CHAP`/`CTOC`), `.opus`/`.ogg` (Vorbis chapters).
  - **Multi-file folder audiobooks:** Folder containing numbered audio files (`01 - Prologue.mp3`, `02 - Chapter 1.mp3`) treated as one logical `audiobook` item with ordered `audiobook_part` `media_files` and synthesized cumulative chapter offsets!
- **Metadata:** Embedded tags (`lofty`: author, narrator/composer, series, sequence, description, embedded cover) + Calibre/Audiobookshelf-compatible `metadata.json` / `.opf` + **OpenLibrary / Audnexus / Google Books** enrichment.
- **Playback & UX:** Millisecond-accurate resume sync across devices, unified virtual timeline across multi-file audiobooks, per-book playback speed memory (`0.75x`–`3.0x`, pitch-preserved), chapter sheet, sleep timer (minutes or "End of Chapter"), timestamped bookmarks & notes, 15s/30s seek controls on OS lock screens & Bluetooth headsets, one-tap offline download.

### 8.5 Podcasts (Video and Audio-Only)
- **Dual Ingestion Model:**
  1. **RSS / Atom Subscriptions:** Background Rust poller (`feed-rs` + `reqwest`) parses standard iTunes/RSS plus **Podcasting 2.0** extensions (`podcast:chapters`, `podcast:transcript`, `podcast:person`, `podcast:alternateEnclosure` for video vs audio variants). Supports both **auto-download into a chosen writable Source** (local disk, encrypted S3, or remote shared source, with configurable retention e.g. keep last N episodes) and **on-demand proxy/cache streaming**.
  2. **Source-Backed Local Podcasts:** Manually placed or uploaded audio/video episodes in a Podcast Library's sources are scanned and grouped into shows automatically.
- **Video + Audio Unified Playback:**
  - Episodes record `media_kind: audio | video`.
  - Video podcasts play in the full video player (supporting HLS/direct play/transcode + PiP) AND allow seamless **background audio continuation** when the user minimizes the player or locks their phone (switching to the audio track seamlessly without losing position!).
  - Supports variable playback speed, show notes rendering (sanitized HTML with clickable timestamps like `14:32`), chapter navigation, synced transcripts (VTT/JSON), episode queue ("Up Next"), and per-show auto-download rules.

### 8.6 Ebooks (EPUB and PDF)
- **Scanning & Parsing (Pure Rust):**
  - **EPUB 2 & 3:** Pure-Rust ZIP + XML parser (`zip` + `quick-xml`) reads `META-INF/container.xml`, OPF metadata (title, creators, series/calibre tags, ISBN, publisher, language, fixed-layout properties), NCX/EPUB3 Nav TOC, spine order, and extracts cover images directly into `content_artifacts`. Detects `META-INF/encryption.xml` DRM and flags `has_drm = true` with a clear UI badge instead of failing silently.
  - **PDF:** Pure-Rust parser (`lopdf` for metadata/outlines/page count + optional `pdfium-render` for crisp page-1 cover thumbnails).
- **Metadata:** Embedded OPF/PDF metadata + Calibre `metadata.opf` sidecars + **OpenLibrary / Google Books** lookup.
- **Reader Engines (`packages/player/reader`):**
  - **EPUB:** Powered by **`foliate-js`** (modern, lightweight, EPUB2/3, fixed-layout & reflowable, CFI location generation). Supports paginated (two-column desktop / single-column mobile) and continuous scroll modes, typography customization (font family including dyslexia-friendly font, size, line height, margins), themes (Light, Sepia, Dark, OLED Black), TOC drawer, in-book search.
  - **PDF:** Powered by **`pdf.js`** configured with **HTTP Range streaming** against `/api/v1/ebooks/{id}/file` (enabling instant page-1 open even on huge PDFs stored in encrypted S3!), fit-width/fit-page/two-page spread, dark/invert reading mode, text selection, outline navigation, page thumbnail strip.
- **Sync & Annotations:** Cross-device reading progress stored as EPUB CFI + percentage (or PDF page + scroll offset), synced via `playback_progress` & WebSocket. Full highlight + bookmark + note support synced via `annotations`. Full offline caching for flights/commutes.

---

## 9. Client Applications (Web, Desktop, Mobile)

### 9.1 Shared Frontend Architecture (`apps/web` + `packages/*`)
- **Stack:** Vite, React 19, TypeScript (strict), Tailwind CSS v4, **shadcn/ui** (Radix UI primitives), TanStack Router, TanStack Query (data fetching + optimistic updates), Zustand (player/reader & upload queue state).
- **Platform Abstraction (`PlatformAdapter`):**
  A clean TypeScript interface injected at boot (`web`, `tauri`, `capacitor`) handling:
  - Secure credential storage (`HttpOnly` cookie/memory on web, OS Keychain in Tauri, Keychain/Keystore in Capacitor)
  - Offline media/ebook cache storage (IndexedDB/OPFS on web, native filesystem on desktop/mobile)
  - Media playback hooks (Web `<video>`/`<audio>` + MediaSession API, native ExoPlayer/AVPlayer/background audio on Capacitor, optional native codecs/OS controls on Tauri)
  - Background resumable upload queue (persisted across app restarts on desktop/mobile)
  - Local worker daemon controls (Desktop-only UI panel)
- **Key UX Pillars:**
  - **Unified Home & Library Switcher:** Clean sidebar grouping Libraries by content type (including clearly badged Federated/Shared libraries), global Command Palette (`Cmd+K` / `Ctrl+K`) for instant FTS5 search across all 6 content types.
  - **Persistent Mini-Player:** Floating bottom bar for Music, Audiobooks, and Podcasts (including video podcast minimize-to-audio) that stays alive while browsing libraries or reading an ebook.
  - **Global Upload Manager:** Drag-and-drop files or entire folder trees onto any writable Library or specific Source (local, S3, or remote worker), showing live per-file progress, pause/resume, conflict resolution, and target source picker.
  - **Admin & Sharing Console:** Visual Source manager (test connection, browse folders/S3 prefixes, configure encryption profile), Library-to-Source mapper, User/Permission matrix, and QR/link Share Invite wizard.

### 9.2 Web Client
- **Deployment Modes:**
  1. **Embedded in every Worker** (compiled static assets bundled via `rust-embed`, served at `/` so `https://my-worker/` works out of the box with zero extra containers).
  2. **Standalone Hosted Web App** (e.g., `app.prism...` static site/PWA) where the user enters any Worker URL or relay address to connect.
- **PWA Support:** Service worker caches app shell + enables offline ebook/audio caching via OPFS where browser storage quotas allow.

### 9.3 Desktop App (Tauri v2) + System Tray Worker Daemon
- **Architecture Decision — Decoupled Supervised Worker Sidecar:**
  - Rather than hosting the worker server inside the WebView lifecycle, the Tauri desktop app bundles the exact `prism-worker` binary as a **Tauri sidecar** (or links `prism-worker-lib` into a `--worker-daemon` subcommand of a lightweight Rust binary).
  - **Why:** Closing the player UI window destroys the WebView (reclaiming ~150–300 MB RAM) while the system tray & pure-Rust `prism-worker` daemon keep running at ~15–30 MB idle RAM, continuing to serve mobile/web clients, federated peers, uploads, and scheduled podcast downloads.
- **Start-with-System & System Tray:**
  - Uses `tauri-plugin-autostart` (OS login item: `launchd` LaunchAgent on macOS, XDG autostart/`systemd --user` on Linux, Startup Registry/Task on Windows) launching in `--tray` headless mode (no window focus steal on boot).
  - **Tray Menu:** Worker status indicator (Online / Scanning / Relay Connected + active stream count), "Open Prism", "Pause/Resume Scanning", "Quick Add Local Folder", "Copy Worker Address / Invite", "Start at Login" toggle, "Quit Prism & Stop Worker".
  - **Secure Local IPC:** Desktop UI communicates with the local worker daemon via a local loopback token / Unix domain socket (named pipe on Windows) for privileged daemon controls (start/stop/restart, native folder picker binding directly to a new local Source, log streaming).
- **Desktop Player Enhancements:** Native OS media keys & Now Playing (macOS MPNowPlayingInfoCenter, Windows SMTC, Linux MPRIS via `souvlaki`), drag-and-drop native directory uploads (preserving folder structure), offline pin/download to local directory, optional `mpv` / native codec path investigated for exotic containers (HEVC/AV1/TrueHD) when system WebView lacks codec support.

### 9.4 Mobile App (Capacitor — iOS & Android)
- **Native Capabilities via Capacitor Plugins:**
  - **Background Audio & Lock-Screen Controls:** Native `AVAudioSession` (iOS) / Foreground `MediaSessionService` (Android) so Music, Audiobooks, and Audio/Video-as-Audio Podcasts keep playing reliably with screen locked, Bluetooth controls, and 15s/30s audiobook/podcast skip buttons.
  - **Video Playback:** Native HLS / direct-play wrapper (AVPlayer on iOS, Media3/ExoPlayer on Android) bridged cleanly for hardware-decoded HEVC/HDR/PiP and AirPlay/Chromecast support, with WebView fallback for UI overlays & ASS subtitles.
  - **Offline Downloads Vault:** Background download manager writing encrypted or app-sandboxed media/ebooks to native storage + local SQLite offline index, with automatic progress sync when back online.
  - **Background Uploads:** Native background HTTP upload tasks (`URLSession` background config on iOS, `WorkManager` on Android) feeding Prism's resumable chunked upload API so large uploads into remote or S3 sources finish even when the app is backgrounded.
  - **Secure Token Storage:** iOS Keychain / Android EncryptedSharedPreferences/Keystore.

---

## 10. Phased Milestones & Done Criteria

### Milestone 0 — Repository Bootstrap & Core Foundations (Weeks 1–2)
- **Deliverables:**
  - Cargo workspace (`prism-core`, `prism-crypto`, `prism-storage`, `prism-db`, `prism-protocol`, `prism-worker-lib`, `prism-worker`) + pnpm workspace (`packages/api-client`, `packages/ui`, `packages/player`, `apps/web`).
  - Worker Ed25519 identity generation, SQLite WAL + FTS5 migration framework, Argon2id + JWT/refresh-token auth, RBAC middleware.
  - `StorageDriver` trait + `LocalFsDriver` + `S3Driver` + `EncryptedStorageDriver` (`PrismCrypt v1` with O(1) seek & AES-SIV optional path obfuscation).
  - OpenAPI (`utoipa`) -> TypeScript (`openapi-typescript`) codegen pipeline & CI lint/test workflow.
- **Done Criteria:**
  - `prism-worker` boots from scratch, bootstraps an admin user, authenticates clients, and passes full unit + property tests on `LocalFs`, `S3` (against MinIO), and `EncryptedStorageDriver` random-access range reads and writes.
  - `apps/web` logs into `prism-worker`, displays authenticated user & server info, and serves embedded inside `prism-worker`.

### Milestone 1 — Libraries, Sources & Resumable Uploads (Weeks 3–4)
- **Deliverables:**
  - Storage Connection, Encryption Profile, Source, and Library CRUD APIs + Admin UI.
  - Many-to-many `library_sources` attachment with priority & include/exclude globs; overlapping/shared prefix handling.
  - Background job queue + physical `source_objects` scanner + `notify` local FS watcher.
  - Resumable chunked upload API (`POST/HEAD/PATCH/POST complete/DELETE`) supporting Local FS, S3, and Encrypted S3 streaming uploads, plus Web Upload Manager UI (drag-and-drop files & folders).
- **Done Criteria:**
  - Two different sources pointing to different prefixes in the same S3 bucket, AND two libraries pointing to the exact same folder/prefix, both scan cleanly without conflicts.
  - A 1+ GB file uploads resumably from the web client into an encrypted S3 source (surviving simulated mid-upload network drop) and is immediately readable via byte-range decryption.

### Milestone 2 — Movies & TV Shows + Transcoding Engine (Weeks 5–8)
- **Deliverables:**
  - Movie & TV filename/folder scanner, `ffprobe` integration, TMDB + local `.nfo` metadata provider, poster/backdrop/trickplay generator.
  - `prism-transcode`: Playback decision engine (Direct Play, Direct Stream/Remux, Audio Transcode, Full HLS fMP4 Transcode), HW accel probing (VideoToolbox, NVENC, VAAPI, QSV), session reaper.
  - Web Video Player (`hls.js`, audio/subtitle track picker, client-side ASS rendering, trickplay scrubbing, Continue Watching / Up Next, cross-device progress sync over WS).
- **Done Criteria:**
  - Movies and multi-season TV shows (including a single TV show split across a local source and an encrypted S3 source!) scan, enrich with TMDB artwork/metadata, play smoothly via Direct Play and on-demand HLS transcode with instant seeking, and sync watch progress live across two browser sessions.

### Milestone 3 — Music, Audiobooks & Podcasts (Weeks 9–12)
- **Deliverables:**
  - **Music:** `lofty`/`symphonia` pure-Rust scanner, MusicBrainz + Cover Art Archive enrichment, gapless audio player, lossless + on-the-fly Opus transcode, playlists, synced lyrics.
  - **Audiobooks:** Single-file (`M4B`/chaptered `MP3`) + multi-file folder audiobook scanner, OpenLibrary/Audnexus metadata, chapter navigation, playback speed memory, sleep timer, timestamped bookmarks.
  - **Podcasts:** RSS/Atom + Podcasting 2.0 poller, auto-download into writable source + retention policies, local podcast file scanning, unified audio & video podcast player with seamless video-to-background-audio switching.
- **Done Criteria:**
  - All three audio/podcast types scan accurately, play via persistent mini-player without interrupting navigation, handle both video and audio-only podcasts, and persist millisecond-accurate progress/speed/bookmarks.

### Milestone 4 — Ebooks (EPUB & PDF) Reader & Sync (Weeks 13–14)
- **Deliverables:**
  - Pure-Rust EPUB 2/3 & PDF scanner/cover extractor + OpenLibrary/Calibre `.opf` metadata enrichment + DRM detection.
  - Byte-range PDF streaming + optional EPUB resource streaming endpoint.
  - Integrated `foliate-js` (EPUB) and `pdf.js` (PDF) readers in `packages/player` with themes, typography controls, TOC, in-book search, highlights, bookmarks, notes, and CFI/page progress sync.
- **Done Criteria:**
  - Reflowable EPUB, fixed-layout EPUB, and 100+ MB PDF stored in encrypted S3 open rapidly (progressive range loading for PDF), render cleanly on desktop & mobile viewports, and sync reading position + highlights across devices.

### Milestone 5 — Cross-Worker Federation & Remote Source Uploads (Weeks 15–18)
- **Deliverables:**
  - `prism-federation`: Ed25519 peer request signing, invite token generation & claim handshake, `share_grants_out` / `share_grants_in` management UI, instant revocation.
  - `RemoteWorkerDriver` + incremental catalog delta sync + proxied streaming & delegated direct transfer tickets.
  - Remote uploads: Client authenticated to Worker B uploads directly into a `read_write` source hosted on Worker A (local drive or S3), with strict enforcement that `read_only` shares reject writes at Worker A.
- **Done Criteria:**
  - Worker A shares a library (`read_only` and `read_write` test cases) with Worker B. A client logged exclusively into Worker B browses, streams (including transcode), and uploads new media directly onto Worker A's local disk; revoking the share on Worker A immediately blocks further access.

### Milestone 6 — Pure-Rust Relay & NAT Traversal (Weeks 19–20)
- **Deliverables:**
  - `prism-relay` standalone binary: outbound persistent QUIC (and TLS/WSS fallback) worker registration, SNI-based zero-knowledge TLS passthrough, automated ACME cert provisioning via relay-forwarded TLS-ALPN-01/DNS-01, peer stream relay, rate limiting & auth tokens.
  - Worker relay client with automatic reconnect, multi-relay failover, and LAN/direct priority fallback.
- **Done Criteria:**
  - A Worker behind simulated double-NAT/firewall connects outbound to `prism-relay`; a browser and a remote peer Worker connect over HTTPS/QUIC, stream video/audio/ebooks, and upload files while packet inspection on `prism-relay` confirms zero plaintext exposure.

### Milestone 7 — Desktop App (Tauri + System Tray Daemon) & Mobile App (Capacitor) (Weeks 21–24)
- **Deliverables:**
  - **Desktop (`apps/desktop`):** Tauri v2 app bundling `prism-worker` sidecar daemon, OS autostart (`--tray`), system tray controls, native folder picker for local sources, OS media keys/Now Playing, local offline pin, installers (DMG/PKG, MSI/NSIS, AppImage/DEB).
  - **Mobile (`apps/mobile`):** Capacitor iOS & Android apps with native background audio/lock-screen controls, native HLS/ExoPlayer/AVPlayer playback, offline downloads vault, background chunked uploads, and secure Keychain/Keystore auth.
  - End-to-end hardening, packaging, documentation, and v1.0 release readiness.
- **Done Criteria:**
  - Desktop app starts silently in system tray at OS login, serves local & remote clients even after the desktop GUI window is closed, and cleanly manages local folders.
  - iOS and Android apps play background audiobooks/music/podcasts with screen locked, stream video, read EPUB/PDF offline, and complete background uploads into a remote worker's source.

---

## 11. Testing Strategy

### 11.1 Unit & Property-Based Testing (Rust)
- **`prism-crypto`:** Property tests (`proptest`) verifying `PrismCrypt v1` round-trip correctness across arbitrary file sizes (0 bytes, 1 byte, chunk-boundary ±1, multi-megabyte) and arbitrary random byte-range reads `[start, end)`; tamper-detection tests (flipped ciphertext bit, swapped chunk indices, truncated tail, modified header) MUST fail authentication; AES-SIV path round-trip & prefix-preservation tests.
- **`prism-storage`:** Shared conformance test suite run against `LocalFsDriver`, `S3Driver`, `EncryptedStorageDriver<LocalFsDriver>`, `EncryptedStorageDriver<S3Driver>`, and `RemoteWorkerDriver`. Explicit path-traversal & symlink-escape fuzzing (`../`, encoded slashes, Windows UNC paths, symlink outside root).
- **`prism-media`:** Golden-file parser test suites for Movie/TV filenames (anime, multi-episode, editions, years), multi-file vs single-file audiobooks, RSS/Podcast 2.0 feeds, EPUB2/EPUB3/DRM fixtures, and PDF metadata.
- **`prism-federation`:** Replay attack tests (reused nonce, stale timestamp), forged Ed25519 signature rejection, `read_only` write rejection, expired/revoked share enforcement.

### 11.2 Integration Testing (Multi-Process Harnesses)
- **Synthetic Media Generator (`tests/fixtures/`):** Deterministic script generating tiny valid test assets (H.264/HEVC MP4 & MKV with SRT/ASS subtitles, FLAC/MP3/M4B with chapters, valid EPUB2/EPUB3, multi-page PDF, local RSS feed server) so CI needs zero copyrighted files.
- **Storage Matrix:** Spin up ephemeral **MinIO** (Docker) in integration tests to validate multi-prefix buckets, overlapping libraries, encrypted S3 streaming/seeking, and interrupted multipart uploads.
- **Multi-Worker Federation Harness:** Spawns Worker A, Worker B, and `prism-relay` in-process/ephemeral ports; runs end-to-end invite -> claim -> catalog sync -> remote stream -> remote upload -> revocation assertions.

### 11.3 Frontend & End-to-End Testing
- **TypeScript Unit/Component:** Vitest + React Testing Library for `packages/api-client`, upload queue state machine (pause/resume/retry), and player/reader state reducers.
- **Web E2E:** Playwright against a live `prism-worker` seeded with synthetic fixtures testing login, library/source creation, drag-and-drop upload, video playback/seek, music queue, audiobook chapters, EPUB/PDF reading + annotation persistence, and cross-worker sharing UI.
- **Desktop & Mobile QA:**
  - Tauri WebDriver / smoke tests verifying daemon startup, tray lifecycle, window close-to-tray without dropping active HTTP streams, and IPC folder binding.
  - Physical/emulator device QA checklist for iOS & Android: lock-screen audio controls, interruption handling (phone calls/Bluetooth disconnect), background upload completion, offline playback/reading in airplane mode.

### 11.4 Performance & Soak Targets
- **Idle Desktop Daemon RAM:** `< 40 MB` RSS when idle with 10,000+ indexed items.
- **Library Scan Throughput:** `>= 1,000` audio/ebook files/sec on local SSD (pure Rust `lofty`/EPUB parsing, zero process spawn per file).
- **Encrypted S3 Seek Latency:** `< 150 ms` added overhead over raw S3 ranged GET (single chunk-aligned GET + XChaCha20 decryption at >500 MB/s per core).
- **Streaming Memory Bound:** Constant bounded memory per concurrent stream/upload (`<= 16 MB` buffer per active stream/upload) regardless of file size (50+ GB 4K remuxes).

---

## 12. Open Questions & Risks

### 12.1 Technical Risks & Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| **FFmpeg Bundling & Licensing (LGPL/GPL)** | Shipping GPL builds (e.g., with `libx264`/`libx265`) inside proprietary/App Store builds creates licensing conflicts; relying solely on system `ffmpeg` hurts desktop UX. | Invoke `ffmpeg`/`ffprobe` as external/sidecar processes (never statically link GPL into Rust binaries); bundle clean LGPL/HW-accel builds or offer one-click managed download on desktop, and clearly document license terms per build target. |
| **Desktop WebView Codec Gaps** | Tauri uses OS WebViews (WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux), which lack MKV/DTS/AC3 and sometimes HEVC/AV1 support, causing unnecessary server transcoding. | Default to Direct Stream (remux) / audio-only transcode when needed; keep `PlatformAdapter` video interface pluggable so an optional native **`libmpv` / GStreamer** rendering backend can be added for desktop power users without changing app architecture. |
| **iOS/Android Background Constraints** | OS aggressively suspends Capacitor WebViews in the background, breaking JS-driven audio queues and JS-driven chunked uploads. | Never rely on WebView JS timers for background audio or large uploads: delegate audio playback to native `AVAudioSession`/`MediaSessionService` and large uploads to native `URLSession`/`WorkManager` Capacitor plugins. |
| **Relay Bandwidth & Abuse** | A public relay forwarding 4K remuxes can incur huge egress bills and invite abuse. | Make `prism-relay` trivial to self-host (single Rust binary); enforce per-worker auth tokens and configurable bandwidth/connection quotas; prioritize LAN discovery and direct P2P/hole-punching before falling back to relay. |
| **S3 Request Costs During Scanning** | Naive periodic scanning of huge S3 buckets generates excessive `LIST` / `HEAD` API calls. | Use prefix-scoped `ListObjectsV2` (returns size + ETag in 1 call per 1,000 objects — zero per-object `HEAD` needed when ETag/size is unchanged!), cache `source_objects` aggressively, and support manual/webhook/scheduled scan intervals. |
| **SQLite Write Contention Under Heavy Load** | Concurrent scanning + trickplay + user progress writes can hit `SQLITE_BUSY`. | Use WAL mode, dedicated single writer/serialized write queue (or `busy_timeout` + short transactions), keep heavy binary blobs (thumbnails, segments) on disk rather than inside SQLite, and isolate DB access behind repository traits so PostgreSQL can be added later for massive multi-tenant deployments. |
| **Cross-Worker Consistency & Offline Peers** | Shared remote workers (especially desktop daemons) go offline when laptops sleep. | Cache remote library metadata & artwork locally on the consuming worker (`share_grants_in` delta mirror) so browsing stays instant; clearly show peer online/offline status badges and gracefully surface "Peer Worker Offline" on playback/upload attempts. |

### 12.2 Open Questions for Alignment Before Implementation

1. **Relay Hosting & Domain Model:** Do you plan to host an official default `prism-relay` instance (e.g., `*.relay.prism...` with automated wildcard/SNI TLS) for zero-config users, or should v1 assume users self-host their own relay / configure Tailscale/reverse proxies?
2. **Metadata API Keys (TMDB):** For Movies & TV enrichment, should Prism ship with a community/project TMDB API key proxy, require each worker admin to enter their own free TMDB key, or support both (bring-your-own key with optional proxy)?
3. **Database Scope for v1:** Is embedded **SQLite (WAL + FTS5)** sufficient as the sole supported database for v1 (keeping standalone + desktop daemon zero-config), or do you require PostgreSQL support from Milestone 0?
4. **Desktop Playback Priority:** For v1 of the Tauri desktop app, is WebView playback + worker remux/transcode acceptable initially, or is native `mpv` direct-play integration a hard requirement for v1?
5. **Remote Library Presentation Default:** When Worker A shares a library with Worker B, should Worker B mount it by default as its own top-level federated library, or primarily expose Worker A's sources so Worker B's admin attaches them into existing/new local libraries (the plan supports both — clarifying the primary UX default will guide the onboarding flow)?
6. **Upload Conflict & Organization Policy:** When a user uploads a movie/track/ebook into a Library (rather than picking an exact folder path inside a Source), should Prism automatically organize it into canonical folder templates (e.g., `Movies/Title (Year)/file.ext`) or place it into an uploads root folder unless a path is specified?
