# Prism — Phase 1 (V1) Implementation Goal Prompt

> **How to use this document:** This is a self-contained implementation goal brief for executing **Phase 1 (V1)** of Prism end-to-end across multiple verifiable cycles. Follow [`docs/PLAN.md`](./PLAN.md) as the architectural source of truth and work through the cycles below in order until every Phase 1 Done Criterion is verified.

---

## 1. Target Repository & Identity

- **Repository Root:** `/Users/cyberpwn/development/workspace/github.com/ArcaneArts/Prism`
- **Remote / Branch:** `origin` (`https://github.com/ArcaneArts/Prism`), branch `main`
- **Architecture Reference:** [`docs/PLAN.md`](./PLAN.md)
- **Commit Identity (Required on every commit):**
  ```sh
  git -c user.name="cyberpwn" -c user.email="danielmillst@gmail.com" commit -m "<message>"
  ```
  *(Do not alter the user's global `~/.gitconfig`.)*
- **Git Sync Policy (Required on every cycle):** Every completed, verified implementation cycle MUST commit its changes cleanly and run `git push origin main` before moving to the next cycle. Never commit broken builds, empty checkpoints, secrets, `.env` files, or `.prism-test-data/`.

---

## 2. Phase 1 Objective (What "Done" Means)

Deliver **Prism V1**: a genuinely daily-drivable, self-hosted **Movies & TV Shows (`Watch`)** replacement for Jellyfin/Plex built on the full production architecture:

1. **Pure-Rust Worker (`prism-worker` + `prism-worker-lib`):**
   - Managed **embedded real PostgreSQL subprocess** by default (storing data in `<worker_data_dir>/pgdata`, bound to local Unix socket / loopback, clean shutdown) AND drop-in support for an external `DATABASE_URL`.
   - Multi-user authentication (Argon2id + Ed25519 JWT + rotating refresh tokens) and RBAC (`is_admin` / `is_owner`, per-library `read` / `read_write` permissions, admin user & library management).
   - **Libraries = Lists of Sources:** Supports raw local folders (`LocalFsDriver`), S3 buckets (`S3Driver`), and per-file encrypted S3 (`EncryptedS3Driver` using `PrismCrypt v1` AES-256-GCM). Supports multiple sources pointing to different prefixes in the same S3 bucket, libraries sharing sources, and multiple libraries/sources targeting the exact same folder or prefix.
   - **Direct Client-to-S3 Encrypted Streaming Priority:** Every encrypted S3 file gets a unique random AES-256-GCM key stored wrapped in PostgreSQL on the Worker. On direct playback/download, the Worker issues a short-lived **S3 Presigned `GET` URL + that file's encryption key** so clients stream directly from S3, decrypt on the fly, optionally cache the key, and cache offline downloads **decrypted** on-device.
   - **Worker FFmpeg Transcoding (`prism-transcode`):** Decision engine prioritizing Direct S3 Encrypted/Raw Play -> Worker Direct Play (local drives) -> Worker Remux (MKV -> fMP4 HLS `-c copy`) -> Worker Audio-Only Transcode -> Worker Adaptive HLS fMP4 Transcode (HW accel auto-probed: VideoToolbox/NVENC/VAAPI/QSV/AMF + `libx264` fallback, idle session reaper).
   - **Two Non-Destructive Ingestion Workflows:**
     - **Passive Folder-as-Source Scanning:** Fast directory/prefix walk makes every file immediately visible and playable by filename inside **`Pending / Uncategorized`** without ever moving or renaming files, while ongoing background jobs probe (`ffprobe`), hash (BLAKE3 + OpenSubtitles 64 KiB head/tail hash), and identify Movies/TV via worker-admin **TMDB API key** + `.nfo` sidecars.
     - **Active "Import All" (Identify-Before-Upload):** User picks a local folder/batch + destination S3 or local source -> Prism identifies every file *before* uploading -> holds & warns on unidentified items with an interactive cover-art TMDB search modal -> writes verified metadata + per-file encryption key to Postgres -> runs parallel resumable encrypted uploads (presigned multipart for S3, chunked streaming for local/remote worker).
2. **Web Client (`apps/web` + `packages/ui`, `packages/player`, `packages/api-client`):**
   - Built with Vite + React + TypeScript + Tailwind v4 + **shadcn/ui** and embedded inside `prism-worker` (`rust-embed`) as well as servable standalone.
   - Netflix-style **`Watch` Tab** (Hero spotlight, Continue Watching, Up Next, Movies, TV Shows, Season/Episode drawer, full cinema player with `hls.js`, trickplay timeline scrubbing, SRT/VTT + client-side ASS subtitles, WebCrypto + ServiceWorker direct encrypted S3 decryptor, live WebSocket progress sync).
   - Clean placeholder/preview shells for **`Listen`** and **`Read`** tabs (deferred to Phase 2), plus a working **`Pending / Uncategorized`** browser (playable immediately by filename + 1-click visual TMDB Identify modal).
   - Full **"Import All"** wizard with pre-upload resolution + parallel resumable upload queue, and an **Admin Console** (Libraries, Sources, S3 connection + CORS helper, Users & per-library read/write permissions, TMDB API key, 1:1 Relay config).
3. **Desktop App (`apps/desktop` — Tauri v2 + System Tray Worker Daemon):**
   - Bundles `prism-worker` as a supervised sidecar daemon.
   - Supports start-with-system silent tray launch (`--tray` via `tauri-plugin-autostart`) and close-to-tray (closing the UI window destroys the WebView while `prism-worker` + embedded Postgres stay running).
   - Includes a native Rust **local loopback HTTP decryptor (`127.0.0.1`)** so WebView `<video>` plays encrypted S3 presigned URLs directly at native speed, plus local decrypted offline caching, native folder picker for Sources & "Import All", and OS media keys (`souvlaki`).
4. **Optional 1:1 Relay (`prism-relay`):**
   - Ultra-simple standalone pure-Rust binary + Docker image (`deploy/docker/Dockerfile.relay`).
   - Strictly **1 relay <-> 1 worker**; worker maintains persistent outbound tunnel; linked clients connect via client linkage-key proof and talk end-to-end encrypted to the worker. Completely optional — direct LAN and direct public-internet connections work with zero relay configured.

---

## 3. Mandatory Operational & Testing Guardrails

Follow these rules strictly on **every single cycle**:

1. **Background Testing Only — Never Steal User Focus:**
   - Run `prism-worker`, `prism-relay`, Docker MinIO, Docker Postgres, Vitest, Cargo tests, and Playwright strictly **headless / in the background**.
   - Never pop open interactive browser windows or foreground GUI apps that rip desktop focus. If a macOS app smoke launch is ever needed, launch strictly in background (`open -g` or headless/tray `--tray` flag) and terminate cleanly when the check finishes.
2. **Test Media Budget — Strict `< 25 GB` Hard Ceiling (Target 1–5 GB):**
   - Store all synthetic & public-domain test fixtures exclusively under `.prism-test-data/` (which MUST be in `.gitignore` from Cycle 1).
   - Use tiny FFmpeg-generated synthetic fixtures (MBs) for fast unit & CI tests.
   - For realistic metadata/TMDB/transcoding/mixed-drive verification, download a curated set of **public-domain** media (e.g., Blender Open Movies such as *Big Buck Bunny*, *Sintel*, *Tears of Steel*; public-domain films such as *Night of the Living Dead (1968)* or *Charade (1963)*; 2–3 public-domain TV episodes such as *Sherlock Holmes (1954)* or *Bonanza*; plus a few tiny public-domain MP3/FLAC/EPUB/PDF samples to test mixed-drive `Pending / Uncategorized` discovery).
   - **Never exceed 25 GB total** across `.prism-test-data/` (media + MinIO data + Postgres data + transcode caches combined). Check `du -sh .prism-test-data` during verification cycles and trim/prefer compact 720p/1080p public-domain encodings so total footprint stays well under 25 GB (ideally < 5 GB).
3. **MinIO on Docker for S3 Testing + Mandatory Cleanup After Every Test Run:**
   - Use **MinIO on Docker** (e.g., `minio/minio:latest`, container name `prism-test-minio`) for all S3, multi-prefix bucket, CORS, presigned URL, encrypted S3 direct streaming, and resumable multipart upload tests.
   - **Always clean up resources** at the end of every test run and before ending every cycle:
     - Stop & remove test Docker containers (`docker rm -f prism-test-minio prism-test-pg prism-test-relay 2>/dev/null || true`).
     - Remove ephemeral test Docker volumes & networks so Docker disk usage never balloons.
     - Terminate any background `prism-worker`, `prism-relay`, or embedded `postgres` test processes.
     - Wipe ephemeral MinIO data dirs, transcode temp segments, and staging uploads once tests complete (and before final goal completion, clean `.prism-test-data/` thoroughly to reclaim disk space!).
4. **TMDB Testing (Live + Deterministic Mock):**
   - Always build a deterministic mock/recorded TMDB HTTP server for unit/integration/CI tests so automated suites pass offline with zero API keys.
   - If `TMDB_API_KEY` or `PRISM_TEST_TMDB_API_KEY` is set in the environment, also run live TMDB identification verification against the public-domain movies & TV shows.
5. **No Shortcut / No Fake Implementations:**
   - Every cycle must compile cleanly (`cargo test`, `cargo clippy`, `pnpm typecheck`, `pnpm build`) and verify real end-to-end behavior — no stubbed crypto, no unencrypted S3 bypass masquerading as encrypted S3, and no skipping cleanup.

---

## 4. Ordered Implementation Cycles

Work through these cycles sequentially. At the end of each cycle: verify all listed checks, clean up temporary Docker/process/disk resources, commit with `cyberpwn <danielmillst@gmail.com>`, and `git push origin main`.

### Cycle 1 — Monorepo & Workspace Scaffold + OpenAPI Codegen
- **Deliverables:**
  - Root `.gitignore` (explicitly ignoring `.prism-test-data/`, `target/`, `node_modules/`, `dist/`, `*.env`, `pgdata/`), `Cargo.toml` workspace, `package.json` + `pnpm-workspace.yaml`.
  - `crates/prism-core` (strongly-typed IDs, content types, config structs, error types).
  - `crates/prism-protocol` (initial auth/info/library/source/item DTOs annotated with `utoipa` + binary/test hook emitting `openapi.json`).
  - `packages/api-client` (`openapi-typescript` codegen script + typed fetch/WS client skeleton), `packages/ui` (Tailwind v4 + shadcn/ui setup), `packages/player` skeleton, `apps/web` (Vite + React + TanStack Router/Query shell).
- **Verification:** `cargo check --workspace`, `cargo test -p prism-core -p prism-protocol`, OpenAPI generation -> `pnpm --filter @prism/api-client generate`, `pnpm typecheck && pnpm build`.
- **Commit & Push:** `chore: scaffold Rust and pnpm monorepo with OpenAPI codegen`

### Cycle 2 — `prism-db` (Embedded Real PostgreSQL Subprocess + Schema) & Multi-User Auth/RBAC
- **Deliverables:**
  - `crates/prism-db`: Managed embedded PostgreSQL subprocess launcher (`postgresql_embedded` or bundled local Postgres initdb/start/stop bound to Unix socket / loopback in `<data_dir>/pgdata`, clean signal handling) + seamless external `DATABASE_URL` support.
  - Full Phase 1 PostgreSQL migrations (`sqlx`): `worker_config`, `users`, `sessions`, `relay_linkage_keys`, `api_keys`, `storage_connections`, `sources`, `source_objects`, `file_encryption_keys`, `libraries`, `library_sources`, `user_library_permissions`, `media_items` (w/ `search_tsv` GIN + `pg_trgm`), `movie_details`, `series_details`, `season_details`, `episode_details`, `people`, `media_credits`, `genres`, `media_tags`, `media_files`, `content_artifacts`, `playback_progress`, `import_batches`, `import_entries`, `upload_sessions`, `jobs`.
  - Auth & RBAC modules in `prism-crypto` + `prism-db`: Worker Ed25519 identity, Argon2id password hashing, 15-min Ed25519 JWTs, rotating refresh tokens with reuse detection, Relay Linkage Key issuance, Admin/Member + per-library `read`/`read_write` authorization checks.
- **Verification:** Run full `prism-db` integration suite against (1) the zero-config embedded Postgres subprocess AND (2) an ephemeral Docker `postgres:16-alpine` container (`prism-test-pg`). Verify graceful embedded Postgres shutdown leaves zero orphan `postgres` processes. Clean up Docker container/volume.
- **Commit & Push:** `feat(db,auth): add managed embedded PostgreSQL, migrations, and multi-user RBAC`

### Cycle 3 — `prism-crypto` (`PrismCrypt v1`) & `prism-storage` (LocalFS + S3 + EncryptedS3 w/ MinIO)
- **Deliverables:**
  - `crates/prism-crypto`: `PrismCrypt v1` random-access chunked **AES-256-GCM** implementation (64-byte authenticated header, 65,536 B plaintext chunks, 12-byte derived nonces, AAD with header + chunk_index + `is_final`, 0-byte file handling, O(1) range-to-chunk math), Worker KEK wrapping for per-file keys & S3 credentials.
  - `crates/prism-storage`: `StorageDriver` trait + `LocalFsDriver` (raw unencrypted, strict root jail, symlink safety, `notify` watcher, atomic staged upload) + `S3Driver` (SigV4 presigned `GET` & multipart `UploadPart`, custom endpoint/path-style for MinIO/R2/B2/AWS, multi-prefix support) + `EncryptedS3Driver` (unique per-file key, O(1) random-access decryption & streaming encryption).
- **Verification:**
  - `proptest` crypto round-trip, arbitrary byte-range seek, tamper/reorder/truncation rejection tests.
  - Spin up Docker **MinIO** (`prism-test-minio`), run storage conformance tests across `LocalFsDriver`, `S3Driver`, and `EncryptedS3Driver`: test 2 sources on different prefixes of 1 bucket, 2 sources on the exact same prefix, presigned `GET` direct ranged download + client-side decryption, and interrupted multipart upload resume.
  - Tear down & clean up `prism-test-minio` and temp dirs.
- **Commit & Push:** `feat(crypto,storage): implement PrismCrypt v1 AES-256-GCM and LocalFS/S3 drivers`

### Cycle 4 — `prism-worker-lib` & `prism-worker`: Core APIs, Passive Scanner & Immediate Pending Availability
- **Deliverables:**
  - `crates/prism-worker-lib` + `crates/prism-worker`: Axum HTTP + WebSocket server (`/api/v1/ws`), bootstrap admin creation, login/refresh/logout, Admin CRUD APIs for storage connections (incl. S3 CORS test), sources (incl. directory/prefix browse), libraries (`mixed` + typed + `library_sources`), users & per-library permissions, TMDB key settings, and durable Postgres `FOR UPDATE SKIP LOCKED` background job runner.
  - Fast passive source scanner (`LocalFs` + `S3 ListObjectsV2` + `notify` watcher): immediately inserts `discovered` `source_objects` + `media_items` visible and streamable by filename via `GET /api/v1/pending` and `GET /api/v1/stream/{file_id}` without ever moving or renaming files!
  - Synthetic media fixture generator (`tests/fixtures/` using `ffmpeg` to generate tiny valid MP4/MKV/SRT/ASS/MP3/EPUB/PDF fixtures).
- **Verification:** Integration tests proving: (1) attaching a mixed folder makes all files playable by filename in `/api/v1/pending` within seconds with zero files moved/modified, (2) overlapping sources/libraries scan cleanly without collisions, (3) non-admin member permissions (`read` vs `read_write`) are enforced strictly. Clean up processes & MinIO.
- **Commit & Push:** `feat(worker): add core Axum APIs, RBAC, job queue, and immediate passive scanner`

### Cycle 5 — `prism-media`: Probing, TMDB Identification & "Import All" Pre-Upload Pipeline
- **Deliverables:**
  - `crates/prism-media`: Movie & TV filename/folder parser (editions, years, multi-version grouping, `S01E01`, multi-episode, Specials, anime/daily patterns), `ffprobe` stream/HDR/chapter inspector (cached by `content_fingerprint`), OpenSubtitles 64 KiB head+tail video hash, external subtitle detector (`.srt`/`.vtt`/`.ass`), local `.nfo` parser, poster/backdrop WebP cache, trickplay sprite sheet + WebVTT generator.
  - TMDB metadata client using worker-admin API key (plus deterministic mock TMDB server for tests).
  - Pre-upload & manual identification APIs: `POST /api/v1/identify/probe`, `GET /api/v1/identify/search` (returning rich cover-art/year/overview candidates), `POST /api/v1/items/{id}/identify`.
  - Resumable upload orchestrator (`POST/HEAD/PATCH/complete/DELETE /api/v1/uploads` + `GET .../parts/{n}/presign`) that stores pre-identified metadata + generates/persists unique per-file encryption key in `file_encryption_keys` for S3 sources, and supports parallel resumable uploads to both encrypted S3 and local drives.
- **Verification:**
  - Download a compact curated set of public-domain Movies & TV episodes + mixed samples into `.prism-test-data/media/` (strictly verify `du -sh .prism-test-data` < 25 GB — target < 5 GB).
  - Run automated tests verifying passive background identification AND "Import All" pre-upload identification (including an intentionally misnamed file held back, manually matched via `/identify/search`, then encrypted and uploaded to Docker MinIO). Clean up MinIO & temp files.
- **Commit & Push:** `feat(media,uploads): add Movie/TV identification, TMDB, trickplay, and resumable Import All APIs`

### Cycle 6 — `prism-transcode` & Direct S3 Encrypted Streaming Decision Engine
- **Deliverables:**
  - `crates/prism-transcode`: Playback decision engine (`POST /api/v1/playback/session` + `POST .../renew`):
    1. **Direct S3 (`s3_direct`):** When direct-playable on S3, returns short-lived SigV4 Presigned `GET` URL + (if encrypted) `decryption: { cipher, chunk_size, file_salt, file_key_b64, plaintext_size }`.
    2. **Worker Direct Play (`worker_stream`):** Local drive HTTP Byte-Range streaming.
    3. **Worker Remux (`worker_hls`):** MKV -> fMP4 HLS with `ffmpeg -c copy`.
    4. **Worker Audio / Adaptive Video Transcode (`worker_hls`):** HW accel probing (VideoToolbox on macOS, NVENC/VAAPI/QSV/AMF on Linux/Windows) with automatic `libx264` fallback, HDR->SDR tonemapping, seek-restart, idle session reaper & disk quota cleanup.
  - Subtitle extraction/serving (`/api/v1/subtitles/{file_id}`) and artifact serving (`/api/v1/artifacts/{id}`).
- **Verification:**
  - Integration test with Docker MinIO proving direct-playable encrypted S3 movie returns `s3_direct`, client fetches aligned ciphertext bytes directly from MinIO and decrypts bit-exact plaintext with **0 media bytes served by Worker**.
  - Integration test proving incompatible container/codec triggers FFmpeg remux/transcode, produces valid `master.m3u8` + `.m4s` segments, seeks cleanly, and reaps temp segment files on session close. Clean up MinIO & temp dirs.
- **Commit & Push:** `feat(transcode): add Direct S3 encrypted playback engine and FFmpeg HLS transcoder`

### Cycle 7 — Shared Web Client (`Watch` Tab, "Import All" UI, Client S3 Decryptor & Admin Console)
- **Deliverables:**
  - `packages/player`: WebCrypto **AES-256-GCM** `PrismCrypt v1` chunk decryptor + ServiceWorker range decryptor (with clean Worker fallback) + key caching; Cinema Video Player (`hls.js`, trickplay scrubber, audio/subtitle track picker, client-side ASS rendering via SubtitlesOctopus/libass WASM, auto-play Next Episode, cross-device WS progress sync).
  - `packages/ui` & `apps/web`:
    - Login/Bootstrap & Server Switcher.
    - Netflix-style **`Watch` Tab** (Hero spotlight, Continue Watching, Up Next, Movies, TV Shows, Season/Episode view, Library filter pills).
    - Clean **`Listen`** & **`Read`** tab shells (labeled Phase 2, linking to `Pending / Uncategorized` for immediate file access).
    - **`Pending / Uncategorized`** view (immediate filename playback + 1-click visual cover-art TMDB Identify modal).
    - **"Import All" Wizard**: pick folder/files + destination source -> local pre-scan & auto-identify -> warn on unidentified items with interactive cover-art TMDB search modal -> parallel resumable client-encrypted upload queue with pause/resume/progress.
    - **Admin Console**: Storage Connections (w/ one-click S3 CORS checker & copyable JSON), Sources (folder/prefix browser + scan trigger), Libraries (multi-source picker), Users & per-library `read`/`read_write` matrix, TMDB API key config, 1:1 Relay config.
  - Embed built `apps/web/dist` inside `prism-worker` via `rust-embed`.
- **Verification:**
  - Vitest unit tests for WebCrypto `PrismCrypt v1` decryptor, Import All state machine, and resumable upload queue.
  - Headless **Playwright E2E** suite against background `prism-worker` + Docker MinIO + public-domain fixtures testing: bootstrap/login, creating local & encrypted S3 sources + libraries, passive scan -> Pending Processing playback, "Import All" with 1 auto-matched + 1 manually matched movie uploaded encrypted to MinIO, Netflix-style `Watch` playback & seeking directly from MinIO, and live progress sync across 2 browser contexts.
  - Tear down worker & MinIO containers/volumes cleanly.
- **Commit & Push:** `feat(web): build Watch tab, Import All wizard, WebCrypto S3 decryptor, and Admin UI`

### Cycle 8 — Optional Simple 1:1 `prism-relay` (Rust Binary + Docker Image)
- **Deliverables:**
  - `crates/prism-relay`: Pure-Rust **1:1 forwarder** (1 relay <-> 1 worker; worker connects outbound via persistent QUIC / TLS-WSS tunnel with shared secret; clients present linkage-key HMAC proof to open forwarded end-to-end encrypted streams to the worker; revoking a device syncs key removal to relay).
  - Relay client integration in `prism-worker-lib` (single optional relay config, auto-reconnect, linkage-key sync) and automatic Direct-first -> Relay-fallback connection manager in `packages/api-client`.
  - Production `deploy/docker/Dockerfile.relay`, `deploy/docker/Dockerfile.worker`, and `deploy/docker/docker-compose.yml` example.
- **Verification:**
  - Build both Docker images (`prism-relay` and `prism-worker`) and run an E2E test: (1) direct connection works with zero relay configured, (2) worker publishes to Docker `prism-relay`, linked client connects through relay, unlinked client is rejected at relay, and encrypted S3 movie still streams directly from MinIO while API/WS traverse the relay.
  - Clean up all test Docker containers, images/temp volumes.
- **Commit & Push:** `feat(relay,deploy): add optional 1:1 prism-relay binary and Docker packaging`

### Cycle 9 — Desktop App (`apps/desktop` — Tauri v2, System Tray Worker Daemon & Loopback Decryptor)
- **Deliverables:**
  - `apps/desktop/src-tauri`: Tauri v2 app wrapping `apps/web` + bundling `prism-worker` as a supervised sidecar daemon.
  - Start-with-system `--tray` silent mode (`tauri-plugin-autostart`), system tray menu (Worker status, Open Prism, Pause/Resume Jobs, Quick Add Local Folder, Start at Login toggle, Quit), and close-to-tray behavior (closing the GUI window destroys WebView while `prism-worker` + embedded Postgres keep running).
  - Native Rust **local loopback HTTP decryptor (`127.0.0.1:<ephemeral_port>`)** for native-speed direct encrypted S3 playback + local decrypted offline download cache.
  - Native OS folder picker wired to Sources & "Import All", OS media keys / Now Playing (`souvlaki`).
- **Verification:**
  - `cargo check` & `cargo test` on `apps/desktop/src-tauri`, `pnpm --filter @prism/desktop build` (verified cleanly in background without stealing desktop focus).
  - Automated Rust smoke test verifying sidecar worker startup, embedded Postgres health, loopback HTTP AES-256-GCM decryptor against Docker MinIO, and clean daemon + Postgres shutdown (zero orphan processes). Clean up MinIO.
- **Commit & Push:** `feat(desktop): add Tauri v2 app, start-with-system tray daemon, and loopback S3 decryptor`

### Cycle 10 — Phase 1 Final End-to-End Verification, Hardening & Disk Cleanup Audit
- **Deliverables:**
  - Full-stack Phase 1 acceptance test pass covering every Done Criterion:
    1. Embedded real Postgres zero-config boot + external Postgres parity.
    2. Multi-user Admin/Member RBAC & per-library `read` / `read_write`.
    3. Multi-prefix S3 sources + overlapping libraries pointing at the exact same folder/prefix.
    4. Passive scan immediate filename playback in `Pending / Uncategorized` (zero files moved) + ongoing TMDB identification on public-domain movies & TV shows.
    5. "Import All" pre-upload identification + manual cover-art search + parallel resumable encrypted S3 upload to MinIO.
    6. Direct client-to-S3 encrypted streaming (verified 0 media bytes proxied through worker) + FFmpeg remux/transcode fallback.
    7. Netflix-style `Watch` tab (Movies + TV Shows, Continue Watching, Up Next, subtitles, trickplay, live WS sync).
    8. Optional 1:1 `prism-relay` Docker test + direct-without-relay test.
    9. Tauri Desktop build + tray daemon & loopback decryptor verification.
  - Fix any bugs, clippy warnings, or doc drift discovered during the acceptance pass.
  - **Final Resource & Disk Cleanup Audit:** Stop/remove all test Docker containers & volumes, verify zero stray `prism-worker`/`prism-relay`/`postgres` processes, remove temporary `.prism-test-data/` caches/media so disk space is fully reclaimed, and verify `git status` is clean.
- **Commit & Push:** `chore: complete Phase 1 E2E verification and hardening`

---

## 5. Goal Completion Checklist

Mark the Phase 1 goal **COMPLETE** only when ALL of the following are true:
- [x] All 10 cycles are implemented, verified, committed with `cyberpwn <danielmillst@gmail.com>`, and pushed to `origin/main`.
- [x] `cargo test --workspace`, `cargo clippy --workspace -- -D warnings`, `pnpm typecheck`, `pnpm test`, `pnpm build`, and headless Playwright E2E all pass.
- [x] Encrypted S3 direct streaming via Docker MinIO is proven end-to-end with 0 media bytes proxied through the worker for direct play.
- [x] Passive scanning (immediate filename playback, zero file moving) and "Import All" (identify before upload + manual cover-art match + parallel resumable upload) are both proven against public-domain media (< 25 GB budget).
- [x] Optional 1:1 `prism-relay` (binary + Docker) and Tauri Desktop app (with tray daemon + loopback decryptor) build and pass verification.
- [x] All Docker test containers/volumes, background test processes, and temporary `.prism-test-data/` files are cleaned up and `git status` is completely clean.
