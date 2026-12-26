# Prism — Phase 4 Implementation Guide & Checklist

> **Scope (Part A):** the [PLAN.md §10 Phase 4](./PLAN.md#phase-4--living-room-native-codecs--ecosystem-post-v1-horizon) feature set, as far as it can be built and proven on one Mac, headless or in a simulator: `prism-cli` backups and key escrow, Prometheus metrics, CBZ/CBR comics in Read, smart offline auto-sync rules, AirPlay and Chromecast, TV sign-in with a code, a 10-foot TV layout and an Android TV build, a native Apple TV app, an optional libmpv desktop player, and CarPlay / Android Auto for Listen.
> **Part B (after hardware testing):** validation on real Apple TV and Android TV boxes, Chromecast and AirPlay receivers, cars and head units, and phones syncing offline in the background (see §4).
> **Parent Blueprint:** [`docs/PLAN.md`](./PLAN.md) | **Prior Phases:** [`PHASE_1.md`](./PHASE_1.md), [`PHASE_2.md`](./PHASE_2.md), [`PHASE_3.md`](./PHASE_3.md)

---

## 1. Core Architectural Invariants (carried over and extended)

1. **Everything in [`PHASE_3.md` §1](./PHASE_3.md#1-core-architectural-invariants-carried-over--extended) still holds:** real PostgreSQL everywhere, server-side kids-profile limits, direct encrypted S3 with 0 worker media bytes, non-destructive analysis, and headless, offline tests that clean up after themselves.
2. **Kids-profile limits reach every new surface.** Offline plans, cast links, the car browse tree and TV clients go through the same SQL rating checks as the catalog.
3. **Documented exceptions to 0 worker media bytes:**
   - Casting without Prism's receiver: AirPlay and Google's Default Media Receiver can't send headers or run PrismCrypt, so a cast plays a short-lived signed worker URL (decrypted or transcoded on the worker). The iOS app's AirPlay audio is the exception: the phone sends the audio itself ([PHASE_5.md](./PHASE_5.md) Cycle 2). With a Cast receiver app ID configured ([PHASE_5.md](./PHASE_5.md) Cycle 1), Chromecasts run Prism's receiver, which reads encrypted S3 files straight from the bucket and decrypts them on the device; only transcodes and its fallback use the worker.
   - CBR / CB7 comics on encrypted S3: RAR and 7z archives are often solid, so their pages are extracted by the worker. CBZ stays direct.
4. **The master key never leaves the machine in the clear.** Backups and escrow files are sealed with a passphrase (Argon2id + PrismCrypt v1).
5. **No fake gates.** Features that depend on something outside Prism (libmpv, a Cast receiver, AirPlay) try the real operation and show its real error.

---

## 2. Data Model (`0010_phase4_ecosystem.sql`)

| Area | Tables / columns |
|---|---|
| TV sign-in | `device_codes` |
| Offline sync | `offline_rules`, `offline_devices`, `offline_device_files` |
| Casting | `cast_links` |
| Metrics | `worker_config.metrics_token_hash` |
| Comics | `ebook_details.reading_direction`, `ebook_details.archive_format`, `ebook_details.comic_pages` |

---

## 3. Execution Cycles (Part A, 1–11)

### Cycle 1: Plan doc, schema & protocol foundations
**Delivered:**
- This document, migration `0010_phase4_ecosystem.sql` (0001–0009 are never edited).
- `prism-protocol::phase4` DTOs for device sign-in, metrics, offline sync, casting, car browsing and comics, registered in OpenAPI; `@prism/api-client` regenerated.

**Verification:** every worker test applies 0010 on a fresh embedded PostgreSQL; `pnpm --filter @prism/api-client generate` and `pnpm typecheck` are clean.

### Cycle 2: `prism-cli`
**Delivered:**
- `prism backup create | verify | restore`: one sealed file holding `pg_dump -Fc`, the master key, artifacts and a manifest. Sealed with Argon2id (passphrase) and PrismCrypt v1. Restore needs an empty data dir and refuses a non-empty database.
- `prism keys export | import | show`: master-key escrow in the same sealed format, with a fingerprint to compare.
- `prism db inspect`, `prism scan --offline` (walks a folder and prints what the scanner would identify, without a worker).
- `prism status | jobs | rescan` against a running worker's API.

**Verification:** `crates/prism-cli/tests/roundtrip_test.rs` backs up a live worker holding an encrypted MinIO file, restores it into a new data dir, signs in and decrypts the file bit-exact; a wrong passphrase fails cleanly (library and binary); key export and import round-trips.

### Cycle 3: Prometheus `/metrics`
**Delivered:**
- Off by default. Admin → Settings → Integrations → Prometheus metrics turns it on and shows a scrape token once; scrapes need `Authorization: Bearer <token>` (401 otherwise, 404 while off).
- HTTP request counts by route template and a latency histogram, bytes served by kind and relay, jobs by type and result, queue depth, live transcodes, Watch Party rooms, DB pool, library storage and build info.
- `docs/SERVER_ADMIN.md` has a sample Prometheus scrape config.

**Verification:** `metrics_test.rs` parses the text with `prometheus-parse` and checks that counters move after a stream and a job, plus 401/404 and token rotation; the `metrics` section of `run_phase4_web_e2e.py` does the same from the Settings dialog.

### Cycle 4: Comics (CBZ / CBR / CB7)
**Delivered:**
- `prism-media::comic`: the format comes from magic bytes, so a `.cbr` that is really a zip is filed and read as CBZ. Pages are image entries in natural order (`page2` before `page10`), skipping `__MACOSX` and dot files. `ComicInfo.xml` gives the series, number, title, writer, year, `Manga=YesAndRightToLeft` and `DoublePage` pages; without it, the series and number come from the file name (`Starfall Rangers 002`). The first page is the cover.
- RAR through the `unrar` crate, which bundles RARLAB's UnRAR source (extraction only, see `SERVER_ADMIN.md` §8); 7z through `sevenz-rust2`.
- Comics are ebooks: `ebook_details` holds the archive format, reading direction and page list, and ComicInfo series feed series progress like EPUB series do. Read's library has a Comics filter.
- `GET /api/v1/items/{id}/comic`: the pages, direction, delivery and saved page. `GET /api/v1/comics/{file_id}/pages/{index}`: a page the worker extracted (all pages in one pass into `data_dir/tmp/comics`, swept after six idle hours).
- Reader (`features/read/readers/comic/`): single page or spread (cover and double pages alone), fit width or height (follows the window until picked), zoom, right-to-left, arrow keys, Page Up/Down, Home/End, swipe and tapping the outer thirds, the next two views preloaded, progress saved per page.
- CBZ is read in the browser from its central directory with ranged reads (`ZipComic` in `@prism/player`), from the worker stream, direct S3, or encrypted S3 decrypted chunk by chunk (0 worker bytes). CBR and CB7 pages come from the worker, which decrypts encrypted S3 files there (the documented exception).
- Encrypted S3 ebooks of every format are now scanned after upload: the worker decrypts the file to a temp copy, reads it and deletes the copy.
- Import All accepts `.cbz`, `.cbr` and `.cb7` as books.

**Verification:**
- `crates/prism-media/tests/comic_test.rs`: CBZ, a real RAR5 CBR, a zip named `.cbr` and a CB7; unit tests for sniffing, natural order and ComicInfo.
- `crates/prism-worker-lib/tests/comics_test.rs`: scan, manifest, ranged CBZ reads, worker pages byte-exact for CBZ and CBR, progress, 404s; with MinIO, an encrypted CBR served by the worker and an encrypted CBZ handed out as direct S3 with decryption.
- `packages/player/src/comicArchive.test.ts` (zip directory, deflate and stored entries, the encrypted source) and `comicViews.test.ts` (spread grouping).
- `run_phase4_web_e2e.py` `comics`: scan results, page turns, spreads, right-to-left, progress in a second browser context, series progress, and a CBZ uploaded through Import All to encrypted MinIO read with 0 worker media requests.
- Fixtures: `tests/fixtures/generate_comic_fixtures.py`.

### Cycle 5: Offline auto-sync rules
**Delivered:**
- `prism-db::repos::offline` + `prism-worker-lib::offline`: per-user, per-profile and per-device offline devices (`GET / PUT / DELETE /api/v1/offline/devices/...`), rules (`POST / PUT / DELETE .../rules/...`), held-file reports (`POST .../report`) and plan evaluation (`GET /api/v1/offline/plan?device_id=`).
- Rule kinds: `next_episodes` (shows in progress or one show), `audiobook_in_progress` (all parts kept together), `playlist` (manual and smart), `podcast_latest` and `bookshelf`, evaluated in rule order, deduplicated, cut to `budget_bytes` (smaller items past an oversized one still fit) and filtered by both the device profile's and the asking session's content limits. `keys_policy` is `playback_session_per_file` (the plan carries no keys).
- `@prism/player` (`offlineSync.ts`): `diffPlan`, `reconcile`, `syncDevice` and `platformVault` (removals first, then downloads in plan order; per-file playback session fetches the key for encrypted S3 files). Wired to the desktop app's decrypted cache (`download_offline_decrypted` + `remove_offline_copy` in `apps/desktop/src-tauri`) and the mobile `OfflineVault` plugin (`packages/mobile-native`). Plain browsers manage rules without storing an offline vault.
- UI (`features/offline/`, Settings → Offline): device registration, storage budget with progress bar, rule creation/edit/pause/delete, planned and skipped files, and `Sync now` when a platform vault is present.

**Verification:**
- `crates/prism-worker-lib/tests/offline_test.rs` + unit tests in `offline.rs`: all five rule kinds, rule order, multi-part audiobooks, storage budget skips, kids-profile restrictions from both device and session, sub-profile isolation, validation and held-file reports.
- `packages/player/src/offlineSync.test.ts` and `packages/mobile-native/src/adapter.test.ts`: `diffPlan`, `reconcile` (order, partial failure, abort), `syncDevice` and `platformVault`.
- `run_phase4_web_e2e.py` `offline`: device registration, bookshelf rule, planned files, budget skip, and `Sync now` downloading + removing an encrypted S3 book through the platform vault adapter.

### Cycle 6: Casting
**Delivered:**
- `prism-db::repos::cast` + `prism-worker-lib::cast`: `POST /api/v1/cast/links` mints a 4-hour, single-file signed URL (`/api/v1/cast/stream/{token}` with `HEAD` and `Range` support, or `/api/v1/cast/hls/{token}/index.m3u8` when transcoding is needed, plus `/api/v1/cast/poster/{token}`); only the BLAKE3 hash of the 256-bit token is stored in `cast_links`. Encrypted S3 media is decrypted or transcoded on the worker (documented exception to 0 worker media bytes).
- `DELETE /api/v1/cast/links/{id}` revokes a link and stops any HLS session; links also fail immediately (`401`) if they expire, if the originating auth session signs out, or if user/profile limits disallow the item.
- AirPlay: `allowsAirPlayForMediaPlayback` enabled on the macOS `WKWebViewConfiguration` in `apps/desktop/src-tauri`, and `webkitShowPlaybackTargetPicker` wired in `@prism/web` (`features/cast/`), automatically swapping local-only `blob:`/loopback encrypted S3 streams to a signed worker URL while wireless playback is active and revoking it on disconnect.
- Chromecast: Google Cast Web Sender SDK (Default Media Receiver `CC1AD845`) with `CastButtons` and `CastActiveBar` in both Watch (`VideoPlayerModal`) and Listen (`NowPlayingSheet`), 5 s progress sync back to the worker, and link revocation + local position handback on receiver disconnect.

**Verification:**
- `crates/prism-worker-lib/tests/cast_test.rs`: single-file scope, `HEAD`/`GET`/`Range` streaming without bearer headers, token non-reuse on regular endpoints, explicit revocation, expiry, session sign-out revocation, and kids-profile limits at creation and mid-cast.
- `apps/desktop/src-tauri` cargo check & tests with `WKWebViewConfiguration` AirPlay setup.
- `run_phase4_web_e2e.py` `casting`: AirPlay picker + wireless handoff on an encrypted S3 movie, and mocked Cast SDK loading the signed worker stream, syncing progress, and revoking on disconnect.

### Cycle 7: TV sign-in and the 10-foot layout
**Delivered:**
- `prism-db::repos::device_auth` + `prism-worker-lib::device_auth`: `POST /api/v1/auth/device/start` (8-char unambiguous code + hashed `device_code`, 10-minute TTL, per-IP rate limit of 15/min), `POST /api/v1/auth/device/token` (TV polling with `slow_down` rate limit, one-time consumption, session creation and profile inheritance), `GET /api/v1/auth/device/lookup`, `POST /api/v1/auth/device/approve` (approve or decline, with optional kids/sub-profile assignment), and `GET /api/v1/auth/device/qr` (SVG QR code).
- Link-a-device dialog (`features/tv/LinkDeviceDialog.tsx`): reachable from Settings → General → Link a TV or device, and opened automatically from `?link=1` or `?link_code=XXXX-XXXX` QR deep links.
- 10-foot TV layout (`features/tv/TvApp.tsx`, `TvAuthScreen.tsx`, `spatialNav.ts`, `useSpatialNav.ts`): activates on `?tv=1` and inside the Android TV Leanback build; geometric 2D D-pad spatial focus (`Arrow*`, `Enter`, `Escape`/`Backspace`/`BrowserBack`), large typography, focus scale & rings, unfolded card subtitles without hover, and auto-focused `Skip Intro` in `VideoPlayerModal`.
- Android TV (`apps/mobile/android`): `LEANBACK_LAUNCHER` intent filter, `@drawable/tv_banner`, `android.software.leanback` and `android.hardware.touchscreen` declared `required="false"`, and `MainActivity` leanback detection setting `PrismAndroidTV` / `window.__PRISM_TV__`.

**Verification:**
- `crates/prism-worker-lib/tests/device_auth_test.rs`: start + QR SVG, `pending` and `slow_down` poll rate limit, approval by a non-admin user with Kids profile inheritance, one-time consumption, expiry, decline (`denied`), and 429 IP start rate limit.
- `apps/web/src/features/tv/spatialNav.test.ts`: Vitest unit check for horizontal shelf and vertical column D-pad moves.
- `sh apps/mobile/scripts/build-android.sh`: `assembleDebug` + plugin JVM tests green; merged `AndroidManifest.xml` verified to contain `android.intent.category.LEANBACK_LAUNCHER`, `@drawable/tv_banner`, and `leanback`/`touchscreen` `required="false"`.
- `run_phase4_web_e2e.py` `tv`: 1920×1080 keyboard-only TV flow signing in via device code + QR deep link, D-pad browsing, opening a movie, playing, skipping intro with `Enter`, and navigating back with `Escape`.

### Cycle 8: Apple TV app (`apps/tv-apple`)
**Delivered:**
- Added `.tvOS(.v15)` to `packages/mobile-native/ios/PrismNativeCore/Package.swift` so `PrismCrypt` and `LoopbackDecryptServer` build natively on tvOS.
- `apps/tv-apple/PrismTVCore` (Swift package shared between tvOS and Swift tests): `PrismTVClient` (device-code start/poll, `watchHome`, `collections`, `collectionDetail`, `itemDetail`, `itemChildren`, `createPlaybackSession`, `updateProgress`, `logout`) and `PrismTVPlaybackResolver` (direct encrypted S3 playback through `LoopbackDecryptServer` with 0 worker media bytes, worker stream token URLs, and `Skip Intro`/`Skip Credits` marker evaluation).
- `apps/tv-apple/PrismTV` (`PrismTV.xcodeproj`, generated from `project.yml`): native tvOS 17 SwiftUI app with `DeviceSignInView` (monospaced 8-char code + CoreImage `CIQRCodeGenerator` QR code + server URL sheet), `MainTabView` (`Home`, `Movies`, `Shows`, `Collections`, `Account` with `.buttonStyle(.card)` shelves), `ItemDetailScreen` (movies, multi-season series, collections), and `PlayerScreen` (`AVPlayerViewController` + 5 s progress heartbeats + `Skip Intro` / `Skip Credits` button).
- Build & test script: `apps/tv-apple/scripts/build-tvos-simulator.sh`.

**Verification:**
- `swift test --package-path packages/mobile-native/ios/PrismNativeCore` green.
- `swift test --package-path apps/tv-apple/PrismTVCore` green, including `testEncryptedS3SessionResolvesThroughLoopbackDecryptServer` and `testLiveWorkerSmokeWhenConfigured` against a live temp `prism-worker` (device-code sign-in -> Watch Home -> movie detail -> ranged stream -> progress heartbeat).
- `xcodebuild -project apps/tv-apple/PrismTV.xcodeproj -scheme PrismTV -sdk appletvsimulator -destination 'generic/platform=tvOS Simulator' CODE_SIGNING_ALLOWED=NO build` green against `appletvsimulator27.0`.
- On-screen smoke test in the tvOS Simulator: `PrismTVUITests/PrismTVSmokeUITests` (XCUITest, step TVOS.4 of `build-tvos-simulator.sh`). `xcodebuild test` boots the "Apple TV 4K (3rd generation) (at 1080p)" simulator headless and launches `PrismTV.app` against the temp worker. The test reads the sign-in code off the screen, approves it as the admin through `/api/v1/auth/device/approve` (what Settings → Link a TV does), and waits for Home to show the worker's movie on the Movies shelf. It passes, and `PRISM_TV_SHOT_DIR` collects `tvos-signin.png` (code and QR) and `tvos-home.png` (Continue Watching and Movies with "Starlight (2024)"), both checked by eye. The T3 device tools don't list tvOS simulators, so the project's own test runner drives this one.
- `PrismTV.app` had no App Transport Security exception for plain-HTTP workers on the local network. While adding the smoke test, `project.yml` gained `NSAllowsLocalNetworking` and `NSLocalNetworkUsageDescription`, as the iOS app has.

### Cycle 9: libmpv desktop engine
**Delivered:**
- `packages/player/src/playerEngine.ts`: the `PlayerEngine` interface (load, play, pause, seek, audio and subtitle tracks, volume, rate, events), `createHtml5PlayerEngine`, `createMpvPlayerEngine` over a `NativeMpvBridge`, `HTML5_CAPABILITIES` / `MPV_CAPABILITIES`, and `startMpvEngine`, which returns the load's own error instead of checking for libmpv first.
- `apps/desktop/src-tauri/src/mpv_engine.rs`: `MpvEngine` opens libmpv with `libloading` when playback starts (`PRISM_LIBMPV_PATH`, then `libmpv.2.dylib` / `libmpv.so.2` / `libmpv-2.dll` and the Homebrew paths). It sets options, observes `time-pos`, `duration`, `paused-for-cache`, `pause` and `track-list/count` on an event thread and reports position, duration, tracks, buffering, pause, end of file and errors. A failed load returns the dynamic loader's message unchanged.
- Tauri commands `mpv_load`, `mpv_play`, `mpv_pause`, `mpv_seek`, `mpv_set_audio_track`, `mpv_set_subtitle_track`, `mpv_set_volume`, `mpv_set_rate` and `mpv_stop`; events reach the page as `prism:mpv-event`. On macOS mpv draws into an `NSView` placed under the `WKWebView` (whose background drawing is turned off while mpv plays); on Windows and X11 it gets the window handle.
- `VideoPlayerModal`: with Settings → Watch → Player engine set to mpv (desktop only), it negotiates with `MPV_CAPABILITIES`, so the worker sends HEVC, AV1 and MKV as they are. Encrypted S3 goes through `resolveEncryptedStreamUrl`, the desktop loopback decryptor, and mpv reads the plain `127.0.0.1` URL. `MpvStage` carries the controls while the page behind the player goes clear (`html.prism-native-video`). If `mpv_load` fails, `MpvFallbackNotice` shows the error, the effect renegotiates with `HTML5_CAPABILITIES` and the `<video>` element plays. Cast and Watch together are hidden while mpv plays.

**Verification:**
- `apps/desktop/src-tauri/tests/mpv_headless.rs`:
  - `headless_mpv_hevc_av1_mkv_or_reports_real_dlopen_error` builds HEVC, AV1 and MKV (two audio tracks plus subtitles) fixtures with ffmpeg and plays each with `vo=null` / `ao=null`: duration, track list, a seek and end of file. libmpv isn't installed on this Mac, so the test took its other branch and checked the real `dlopen` error (`Failed to load libmpv (libmpv.2.dylib: dlopen(libmpv.2.dylib, 0x0005): tried: … (no such file) …)`). IINA's bundled `libmpv.2.dylib` doesn't load outside IINA either (`Symbol not found: _pl_log_create_349`). `PRISM_TEST_LIBMPV_PATH` points the test at a libmpv elsewhere.
  - `dynamic_ffi_mpv_engine_commands_events_and_loopback_s3_decrypt` compiles a C stand-in for libmpv's client API, loads it through the same `dlopen` path and drives every command. It fetches an AES-256-GCM S3 object through `LoopbackDecryptorServer` and checks duration, tracks, track switching, seek position and end of file.
- `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings` green.
- `packages/player/src/playerEngine.test.ts`: command forwarding, event mapping, and `startMpvEngine` returning Tauri's rejected string and tearing the bridge down.
- `run_phase4_web_e2e.py` `engine`:
  - The Settings switch is stored.
  - An encrypted S3 movie loads in mpv from the loopback URL, using mpv's capability list.
  - Audio, subtitle, rate and pause commands are sent.
  - Progress syncs from mpv's clock, and `stop` runs on close.
  - A rejected `mpv_load` shows the loader message, renegotiates with HTML5 capabilities and plays a VP9 WebM in `<video>`.

### Cycle 10: Car
**Delivered:**
- `crates/prism-worker-lib/src/car.rs`: `GET /api/v1/car/browse?node=&device_id=`. The root lists Recent, Playlists, Albums, Audiobooks, Podcasts and Downloads. Folders are `album:<id>`, `playlist:<id>` and `podcast:<show name>`, and a playable leaf's `id` is its item id. Album tracks come in disc and track order, and audiobooks in progress come first. Podcasts are grouped by show name. Downloads lists what `device_id` last reported holding through the offline sync. Every query uses the session's libraries and profile limits, and progress is the profile's own. `CarNodeDto` gained `item_kind`, so the app queues audiobooks and episodes correctly.
- Android Auto (`packages/mobile-native/android`):
  - `CarBrowse.kt`: `CarBrowseClient`, `CarLibrary` (cached pages, queue from the picked item's folder), `CarBridge` and `CarTransport`. Plain Kotlin.
  - `PrismCarService`: a Media3 `MediaLibraryService` over that tree. Its `CarPlayer`, a `SimpleBasePlayer`, mirrors what the web player reports through `BackgroundAudioService` and sends transport buttons back as remote commands. Picking an item sends the queue to the web player as a `playItems` remote command. It leaves the media notification to `BackgroundAudioService`.
  - `res/xml/automotive_app_desc.xml` and the `com.google.android.gms.car.application` metadata.
  - The service is exported with the `MediaLibraryService` and `MediaBrowserService` intent filters.
- CarPlay:
  - `PrismNativeCore/CarBrowse.swift`: client, `CarLibrary` actor and `CarPlayItems` payload.
  - `PrismNativePlugin/PrismCarPlay.swift`: `PrismCarPlaySceneDelegate` (`CPTemplateApplicationSceneDelegate`). It shows a `CPTabBarTemplate` with a `CPListTemplate` per branch, pushes list templates for folders, shows artwork and listening progress, and opens `CPNowPlayingTemplate.shared`, which reads the `MPNowPlayingInfoCenter` state the app already publishes.
  - The app's `Info.plist` declares the `CPTemplateApplicationSceneSessionRoleApplication` scene.
- Plugin methods `setCarSession` / `clearCarSession` on both platforms. `mobileBridge.ts` pushes the worker URL, access token and offline device id whenever sign-in changes, and clears them on logout. `dispatchRemoteCommand` handles `playItems` by calling `audioStore.playQueue`.

**Verification:**
- `crates/prism-worker-lib/tests/car_test.rs`:
  - root order and every branch;
  - track order, audiobook order, newest-first episodes, and a show name containing a colon;
  - downloads per device; 404s for unknown nodes and a missing album or playlist; 401 without a token;
  - a TV-G Kids profile that loses the R album, the R track in a shared playlist, and direct access to the album.
- The `car::tests::node_ids_round_trip` unit test.
- `CarBrowseTest.kt`: 8 JVM tests against a socket HTTP server, covering parsing, token-scoped artwork, colon and space node ids, the device id only on Downloads, signed-out / 401 / 503 errors, queue building, the `playItems` payload and seek mapping. `sh apps/mobile/scripts/build-android.sh` runs the plugin JVM tests and `assembleDebug`. The merged manifest has `PrismCarService`, both intent filters and the car metadata.
- `swift test --package-path packages/mobile-native/ios/PrismNativeCore`: 18 tests, 6 of them `CarBrowseTests` through a stub `URLProtocol`.
- `sh apps/mobile/scripts/build-ios-simulator.sh` builds the app, including the CarPlay scene delegate, for the iOS Simulator.
- `packages/mobile-native/src/adapter.test.ts`: `playItems` dispatch with clamping, `syncCarSession`, and clearing the car session on logout.

### Cycle 11: Acceptance suite, docs and screenshots
**Delivered:**
- `tests/e2e/run_phase4_acceptance.sh` runs `run_phase3_acceptance.sh` (which runs Phases 1 and 2), then:
  - P4.1–P4.2: `prism-cli` tests against a Docker MinIO;
  - P4.3: the `metrics`, `comics`, `offline`, `cast`, `device_auth` and `car` worker suites, `prism-media`'s `comic_test` and the worker unit tests;
  - P4.4: `pnpm test`;
  - P4.5: desktop clippy and `mpv_headless`;
  - P4.6–P4.7: the web build, then `build-android.sh`, plus a check that the merged manifest has the Leanback launcher, `PrismCarService`, the `MediaLibraryService` filter and the car metadata;
  - P4.8: PrismNativeCore Swift tests and the iOS Simulator build;
  - P4.9: `build-tvos-simulator.sh`, including its live temp-worker Swift tests and the on-screen XCUITest smoke test in the tvOS Simulator;
  - P4.10: `run_phase4_web_e2e.py`.

  It ends with the 25 GiB disk check and the same cleanup audit as Phase 3: no `prism-test-*` Docker resources, no stray worker, relay or embedded PostgreSQL, no test data or build temp, and an unchanged working tree. `PRISM_SKIP_PHASE3=1` skips the Phase 1–3 suites when iterating locally.
- `run_phase4_web_e2e.py` creates `PRISM_TEST_DATA_DIR` before using it. Its screenshot helper can scroll a control into view at each width, so the phone shot of the cast panel shows the panel.
- `mobileBridge.ts` loads the auth store lazily, so its Node test suite loads again (the first acceptance run caught this).
- Docs: this file, `UI.md` (comic reader, offline rules, casting, desktop player engine, car, TV mode and device linking) and `SERVER_ADMIN.md` (backups and key escrow, metrics, comics, casting, TV sign-in with a code, offline plans, the car browse tree and the new tests).

**Verification:**
- `bash tests/e2e/run_phase4_acceptance.sh` passed end to end: Phases 1, 2 and 3 (the Phase 3 Watch Together run needed no retry), then P4.1–P4.10. The audit reported 0 `prism-test` Docker resources, 0 stray processes, test data and build temp removed, and an unchanged working tree.
- Screenshots from `PRISM_P4_SHOTS`, checked by eye at desktop and phone (390×844) widths in light and dark:
  - the comic reader (single page, spread, right-to-left, encrypted S3) and the comics shelf;
  - offline rules, including the over-budget "Skipped" list;
  - cast controls in Now Playing;
  - the device link dialog (centered on desktop, a bottom flyout on phone);
  - the metrics dialog, the player engine setting and the libmpv fallback notice;
  - TV mode at 1920×1080: sign-in code and QR, Home with the focused tab, and detail with Play focused.

---

## 4. Deferred to Part B (after hardware testing)
- Real Apple TV, Android TV, Chromecast, AirPlay and car head-unit testing.
- ~~A custom Cast receiver that decrypts PrismCrypt on the device.~~ Built in [PHASE_5.md](./PHASE_5.md) Cycle 1; it needs a registered Cast app ID and a real Chromecast to try.
- Background offline sync on phones (BGTaskScheduler, WorkManager) with real network conditions. The jobs are built in [PHASE_5.md](./PHASE_5.md) Cycle 4. Watching the OS wake them on real Wi-Fi and cellular is still to do.
- CarPlay needs Apple to grant the `com.apple.developer.carplay-audio` entitlement for the app ID before the scene can run on a head unit or in the CarPlay Simulator. Android Auto needs the Desktop Head Unit (not installed here) or a car. ~~Starting playback from the car with the app closed~~ is built in [PHASE_5.md](./PHASE_5.md) Cycle 3; trying it still needs a head unit.
- ~~The mpv picture inside the desktop window, and the headless HEVC / AV1 / MKV run against a real libmpv~~: verified on macOS in [Phase 7](./PHASE_7.md), Cycles 55–59 and 214. Windows and Linux are still to do. ~~Sidecar subtitle files aren't handed to mpv yet~~: the scanner files them and mpv gets them since [PHASE_5.md](./PHASE_5.md) Cycle 5.

---

## 5. Part A Completion Checklist
- [x] **Cycle 1:** PHASE_4.md, migration 0010, Phase 4 DTOs, OpenAPI/TS regenerated.
- [x] **Cycle 2:** `prism-cli` backup / restore / keys / inspect / offline scan / API commands; MinIO round trip.
- [x] **Cycle 3:** `/metrics` with admin toggle, scrape token and sample config.
- [x] **Cycle 4:** CBZ / CBR / CB7 scanning and reader; CBZ direct from encrypted S3.
- [x] **Cycle 5:** Offline plan endpoint, reconcile module and rules UI.
- [x] **Cycle 6:** Signed cast links, AirPlay and Chromecast.
- [x] **Cycle 7:** Device-code sign-in, TV layout and Android TV build.
- [x] **Cycle 8:** Apple TV app builds for the tvOS Simulator, its Swift tests pass against a live temp worker, and a simulator smoke test signs in by code and loads Home.
- [x] **Cycle 9:** libmpv engine with HTML5 fallback.
- [x] **Cycle 10:** Car browse API, Android Auto service and CarPlay templates.
- [x] **Cycle 11:** `run_phase4_acceptance.sh` green, docs and screenshots.
