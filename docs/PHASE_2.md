# Prism — Phase 2 Implementation Guide & Checklist

> **Scope:** Complete all 6 owned media types across Web, Desktop (Tauri v2), and Mobile (Capacitor iOS & Android): **`Listen`** (Music, Audiobooks, Audio-Only Podcasts), **Video Podcasts** in `Watch`, **`Read`** (EPUB 2/3 & progressive byte-range PDF), unified 6-type **"Import All"**, and **Mobile App** with native Swift/Kotlin loopback AES-256-GCM S3 decryptor & background audio.
> **Parent Blueprint:** [`docs/PLAN.md`](./PLAN.md) | **Prior Phase:** [`docs/PHASE_1.md`](./PHASE_1.md)

---

## 1. Core Architectural Invariants (Carried Over & Extended)
1. **Real PostgreSQL Everywhere:** All new tables (`music_album_details`, `music_track_details`, `audiobook_details`, `media_chapters`, `podcast_show_details`, `podcast_episode_details`, `ebook_details`) live in `0002_phase2_listen_read_podcasts.sql` and pass both embedded PostgreSQL subprocess and external Docker PostgreSQL parity tests.
2. **Direct Encrypted S3 Priority (0 Worker Media Bytes):** Music, Audiobooks, Video & Audio Podcasts, EPUBs, and progressive byte-range PDFs stored on encrypted S3 use `DeliveryMode::S3Direct` (Presigned `GET` URL + per-file `PrismCrypt v1` AES-256-GCM key). Clients decrypt on the fly (WebCrypto on Web, Rust loopback proxy on Desktop, Swift/Kotlin loopback proxy on Mobile) and cache offline downloads decrypted on-device.
3. **Zero File Moving / Non-Destructive Passive Scanning:** Local drives and multi-file audiobook folders are never moved or renamed; virtual timelines and hierarchies are modeled strictly in PostgreSQL.
4. **Owned Podcasts Only (No Live RSS):** Video Podcasts appear in `Watch` (with minimize-to-background-audio handoff); Audio-Only Podcasts appear in `Listen`.
5. **Storage & Cleanup Discipline:** Test fixtures stay under `< 25 GB` (target `< 50 MB`) inside gitignored `.prism-test-data/`. All Docker containers (`cgr.dev/chainguard/minio:latest`, `postgres:16-alpine`), volumes, networks, background daemons, and temp files are cleaned up after every test run.

---

## 2. Execution Cycles (1–8)

### Cycle 1 — Phase 2 Plan Doc, PostgreSQL Schema & Protocol Foundations
- Author `docs/PHASE_2.md`, migration `0002_phase2_listen_read_podcasts.sql`, Phase 2 repo module (`crates/prism-db/src/repos/phase2.rs`), configurable provider base URLs in `WorkerRuntimeConfig`, and full Phase 2 DTOs in `prism-protocol` + regenerated OpenAPI TypeScript types.
- **Verification:** `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (embedded + Docker Postgres 16 parity), `pnpm generate:api && pnpm typecheck`.
- **Commit:** `feat(db,protocol): add Phase 2 schema, repos, and Listen/Read/Podcast DTOs`

### Cycle 2 — Pure-Rust Music, Audiobook & Owned Podcast Scanners + Metadata Providers
- `prism-media`: pure-Rust `lofty` + `symphonia` audio scanner (FLAC/MP3/M4A/M4B/Opus/Ogg/WAV), cover/folder art, `.lrc` synced lyrics, ReplayGain, single-file & multi-file folder Audiobook virtual chapter timeline, Video vs Audio-Only Podcast classifier, and **MusicBrainz + Cover Art Archive** & **OpenLibrary + Audnexus** metadata clients.
- Extend `tests/fixtures/generate_fixtures.sh` with compact audio, audiobook, and podcast fixtures.
- **Verification:** Golden unit tests, offline mock MusicBrainz/OpenLibrary/Audnexus integration tests, untouched-inode verification.
- **Commit:** `feat(media): add pure-Rust Music, Audiobook, and Podcast scanners and metadata clients`

### Cycle 3 — Pure-Rust EPUB/PDF Scanners & `Listen`/`Read` Worker APIs
- `prism-media`: pure-Rust EPUB 2/3 (`zip` + `quick-xml`: OPF, spine, TOC, cover extraction, DRM flag) & PDF (`lopdf`: metadata, page count, outline, DRM flag) + Calibre `.opf` enrichment.
- `prism-worker-lib` & `prism-transcode`: `GET /api/v1/listen/home`, `GET /api/v1/read/home`, chapter/TOC/lyrics details, optional audio bandwidth transcode (`FLAC -> Opus/AAC`), and unified 6-type `/api/v1/identify/probe`, `/api/v1/identify/search`, and background scanner/identifier jobs.
- **Verification:** Rust integration tests with embedded Postgres + Docker MinIO proving `DeliveryMode::S3Direct` (0 media bytes through Worker) across Music, Audiobooks, Podcasts, EPUB, and PDF.
- **Commit:** `feat(worker,media): add EPUB/PDF scanners, Listen/Read APIs, and 6-type identification`

### Cycle 4 — `Listen` Tab UI, Persistent Mini-Player & Video Podcast Background Audio
- Global Zustand audio player store, `packages/player` WebCrypto direct encrypted S3 audio loader + queue (songs follow each other without a pause since [Phase 7, Cycle 250](./PHASE_7.md#cycle-250-albums-without-pauses-and-repeat-one)), full `ListenTab` (`Music`, `Audiobooks`, `Audio Podcasts`, `Queue`), persistent bottom `MiniPlayer` + expandable `NowPlayingSheet` (album art, `.lrc` lyrics, chapters, `0.75x`–`3.0x` speed, sleep timer, 15s/30s skip, WS progress sync), and Video Podcast "Minimize to Audio" handoff from `WatchTab`.
- **Verification:** Vitest unit tests (queue, speed, sleep timer, multi-file audiobook timeline), `pnpm typecheck && pnpm test && pnpm build`.
- **Commit:** `feat(web,player): build Listen tab, persistent mini-player, and video podcast audio handoff`

### Cycle 5 — `Read` Tab UI: EPUB & Progressive Ranged Encrypted-S3 PDF E-Reader
- `packages/player/src/readerTransport.ts`: `PrismCrypt v1` AES-256-GCM ranged byte-fetch transport for `pdf.js` (`PDFDataRangeTransport`) and EPUB direct S3 loader.
- Full `ReadTab` bookshelf (`Currently Reading` progress rings, EPUB/PDF filters, DRM badges), `EpubReaderModal` (paginated/scroll, typography, Light/Sepia/Dark/OLED themes, TOC, search, CFI sync), and `PdfReaderModal` (progressive ranged `pdf.js`, fit-width/fit-page/two-page spread, dark/invert mode, outline, page sync).
- **Verification:** Vitest tests proving progressive ranged PDF transport fetches only requested encrypted S3 chunks and decrypts bit-exact plaintext; `pnpm typecheck && pnpm test && pnpm build`.
- **Commit:** `feat(web,player): add Read tab with EPUB reader and progressive ranged encrypted-S3 PDF`

### Cycle 6 — Unified 6-Type "Import All" Wizard & Full Web Playwright E2E
- Upgrade `ImportAllTab` & `IdentifyModal` for mixed 6-type batches (TMDB + MusicBrainz + OpenLibrary + Podcast metadata), parallel resumable encrypted uploads, and rebuild embedded web UI in `prism-worker`.
- Headless Playwright E2E (`tests/e2e/run_phase2_web_e2e.py`) against live `prism-worker` + Docker MinIO + mock providers covering all 6 content types, direct encrypted S3 streaming, progressive ranged PDF, and unified "Import All".
- **Commit:** `feat(web,e2e): upgrade Import All for all 6 media types and add Phase 2 Playwright E2E`

### Cycle 7 — Mobile App (`apps/mobile` — Capacitor iOS & Android + Native Loopback S3 Decryptor)
- Scaffold `apps/mobile` (`@prism/mobile`, Capacitor iOS & Android) + first-party `prism-native` plugin:
  - TypeScript API + `apps/web/src/lib/mobileBridge.ts` (`window.__PRISM_PLATFORM__`, `runtime: "mobile"`).
  - Real **Swift (iOS)** (`PrismCrypt.swift` CryptoKit AES-256-GCM, `LoopbackDecryptServer.swift` `NWListener`, `BackgroundAudioManager.swift` `AVAudioSession` + `MPNowPlayingInfoCenter` + 15s/30s `MPRemoteCommandCenter`, `OfflineVault.swift`, `KeychainStore.swift`).
  - Real **Kotlin (Android)** (`PrismCrypt.kt` `javax.crypto.Cipher`, `LoopbackDecryptServer.kt`, `BackgroundAudioService.kt` MediaSession + 15s/30s skip, `OfflineVault.kt`, `KeystoreManager.kt`).
- **Verification:** Rust-generated `PrismCrypt v1` cross-language test vectors verified bit-for-bit in Swift CLI tests, headless `xcodebuild` iOS Simulator build, `pnpm --filter @prism/mobile build`, and `cap sync`.
- **Commit:** `feat(mobile): add Capacitor iOS/Android app and native loopback S3 decryptor plugin`
- **Delivered layout & verification commands:**
  - `packages/mobile-native` — Capacitor 7 plugin `@prism/mobile-native` (JS name `PrismNative`). SPM entry `Package.swift` (product `PrismMobileNative`) + CocoaPods `PrismMobileNative.podspec`; Capacitor-free Swift core in `ios/PrismNativeCore` (`PrismCrypt.swift`, `LoopbackDecryptServer.swift`, `OfflineVault.swift`); Capacitor layer in `ios/Sources/PrismNativePlugin` (`PrismNativePlugin.swift`, `BackgroundAudioManager.swift`, `KeychainStore.swift`, `BackgroundUploadManager.swift`); Kotlin in `android/src/main/java/art/arcane/prism/mobilenative` (`PrismCrypt.kt`, `LoopbackDecryptServer.kt`, `OfflineVault.kt`, `BackgroundAudioService.kt`, `KeystoreManager.kt`, `BackgroundUploadWorker.kt`, `PrismNativePlugin.kt`).
  - Cross-language vectors: `packages/mobile-native/test-vectors/prismcrypt_v1_vectors.json`, generated and drift-checked by `cargo test -p prism-crypto --test cross_language_vectors` (regenerate with `PRISM_REGEN_VECTORS=1`).
  - `swift test --package-path packages/mobile-native/ios/PrismNativeCore` — Swift encrypts bit-identically to Rust, decrypts Rust ciphertext, range plans match, tamper rejection, loopback `206` streaming against a fake ranged S3 (only chunk-aligned ciphertext fetched), offline vault.
  - `sh apps/mobile/scripts/build-android.sh` — `cap sync android`, Kotlin JVM unit tests against the same vectors (`:prism-mobile-native:testDebugUnitTest`), and `:app:assembleDebug` (no emulator).
  - `sh apps/mobile/scripts/build-ios-simulator.sh` — `cap sync ios` + headless `xcodebuild` for `generic/platform=iOS Simulator` with `CODE_SIGNING_ALLOWED=NO` (Simulator is never booted).
  - `apps/web/src/lib/mobileBridge.ts` installs `window.__PRISM_PLATFORM__` (`runtime: "mobile"`) when running inside Capacitor; lock-screen / notification commands drive the persistent audio store; sign-out calls `PlatformAdapter.onLogout` (clears Now Playing, wipes the decrypted vault and Keychain/Keystore entries).
  - Platform floors: iOS app target 15.0 (Xcode 27 minimum; packages declare 14.0 for Capacitor SPM), Android `minSdk` 26.

### Cycle 8 — Phase 2 Full E2E Acceptance Suite, Hardening & Disk Cleanup Audit
- Add `tests/e2e/run_phase2_acceptance.sh` running all Phase 1 + Phase 2 checks (clippy, typecheck, unit tests, embedded & Docker Postgres, Docker MinIO, desktop daemon/loopback tests, public-domain/synthetic 6-type untouched-inode check, headless Playwright E2E, Swift `PrismCrypt` vector verification, headless iOS `xcodebuild`).
- Final resource/disk cleanup audit (zero Docker containers/volumes/networks, zero stray processes, `.prism-test-data/` removed, clean `git status`).
- **Commit:** `chore: complete Phase 2 E2E verification and hardening`
- **Delivered:** `bash tests/e2e/run_phase2_acceptance.sh` runs the full Phase 1 suite (`run_phase1_acceptance.sh`), then: OpenAPI→TS contract drift check, Rust cross-language vector drift check, the Phase 2 Playwright E2E, `swift test` for `PrismNativeCore`, headless iOS `xcodebuild`, Android JVM tests + `assembleDebug`, `.prism-test-data` 25 GiB budget checks, and a final audit (0 `prism-test*` containers/volumes/networks, 0 stray `prism-worker`/`prism-relay`/embedded-PG processes, `.prism-test-data` removed, working tree unchanged by the run).
- **Hardening found during the run:** the Phase 2 E2E now also proves, in the browser, Direct Encrypted S3 for **video, audio and EPUB** (not only the ranged PDF) by uploading uniquely-identified MP4/FLAC/EPUB through Import All and asserting direct MinIO GETs, zero `/api/v1/stream`/`/api/v1/transcode` requests, and SHA-256-identical decrypted blobs; passive scanning now waits for Movies + TV (TMDB TV mock added) and asserts every one of the 16 source fixtures keeps its inode/size/mtime.

---

## 3. Goal Completion Checklist

Mark the Phase 2 goal **COMPLETE** only when ALL of the following are true:
- [x] All 8 cycles are implemented, verified, committed with `cyberpwn <danielmillst@gmail.com>`, and pushed to `origin/main`.
- [x] `cargo clippy --workspace --all-targets -- -D warnings`, Desktop clippy, `cargo test --workspace`, Desktop tests, `pnpm typecheck`, `pnpm test`, `pnpm build`, and headless Playwright E2E all pass across all 6 content types.
- [x] Direct encrypted S3 streaming via Docker MinIO is proven with 0 media bytes proxied through Worker across video, audio, EPUB, and progressive byte-range PDF.
- [x] Unified 6-type "Import All" and non-destructive passive scanning (untouched inodes) both pass (< 25 GB cap).
- [x] Capacitor Mobile app (`apps/mobile`) with native Swift & Kotlin `PrismCrypt v1` loopback decryptor, background audio/lock-screen controls, decrypted offline vault, and secure storage builds cleanly and passes Swift cross-language crypto vector verification + headless iOS `xcodebuild`.
- [x] All Docker test containers/volumes, background processes, and temporary `.prism-test-data/` files are cleaned up and `git status` is completely clean.
