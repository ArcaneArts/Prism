# Prism — Phase 5 Implementation Guide & Checklist

> **Scope:** refinements, enhancements and new features before hardware testing: a custom Chromecast receiver that decrypts on the device, AirPlay from Listen and the iOS route picker, car playback without the app running, background offline sync on phones, more of the libmpv engine, the performance and UX fixes from the Cycle 0 audit, and four new features (search, seek-bar previews, Up Next, per-book speed and skip silence).
> **Not in scope:** registering a Cast app ID, requesting the CarPlay entitlement, AirPlay/MFi paperwork and store submissions. Everything is built so it works once those exist, and keeps today's behavior until then.
> **Part B (after hardware testing):** everything in [PHASE_4.md §4](./PHASE_4.md#4-deferred-to-part-b-after-hardware-testing), plus this phase's own list in §4.
> **Parent Blueprint:** [`docs/PLAN.md`](./PLAN.md) | **Prior Phases:** [`PHASE_1.md`](./PHASE_1.md) … [`PHASE_4.md`](./PHASE_4.md)

---

## 1. Core Architectural Invariants (carried over)

1. **Everything in [`PHASE_4.md` §1](./PHASE_4.md#1-core-architectural-invariants-carried-over-and-extended) still holds.**
2. **IDs and entitlements are configuration.** A Cast receiver app ID is a worker setting (or `PRISM_CAST_APP_ID`); unset means the Default Media Receiver and the Phase 4 behavior. Nothing checks for an entitlement before trying; the platform's own error is shown.
3. **A custom receiver gets one file's key for as long as its cast link lives.** It asks for it with the link token; an expired, revoked or kids-blocked link gets nothing.
4. **Performance changes come with numbers.** `crates/prism-worker-lib/tests/perf_probe_test.rs` (ignored by default) times the hot read paths over a 21k-item synthetic library; before and after numbers go into the cycle's notes.

---

## 2. Data Model

One migration per cycle that needs one. Migrations 0001–0010 are never edited.

| Migration | Area | Tables / columns |
|---|---|---|
| `0011_cast_receiver.sql` | Casting | `worker_config.cast_receiver_app_id`, `cast_links.direct` |
| (none) | Offline sync | Cycle 4 needed no migration: Wi-Fi only and charging only are settings on the phone, not the worker. |
| (none) | Performance | Cycle 6 needed no migration: the batched queries use the detail tables' primary keys. |
| `0012_user_item_prefs.sql` | Listening | `user_item_prefs` (per user and item: playback speed, skip silence) |

---

## 3. Execution Cycles

### Cycle 0: Audit and plan
**Delivered:**
- `scripts/ui-shots.py` takes `--only phone,tablet,desktop,wide` and `--scheme light|dark`. The audit shot all four widths (390, 820, 1280 and 1920 px) in both schemes: 248 screenshots per scheme, no page errors.
- `perf_probe_test.rs`: seeds 4,000 movies, 200 shows (6,000 episodes), 600 albums (7,200 tracks), 300 audiobooks, 800 podcast episodes and 1,500 books, then times 13 endpoints.
- This document.

**Findings** (debug build, p50 over 25 runs):

| Endpoint | p50 | p95 | Response |
|---|---|---|---|
| `/api/v1/watch/home` | 54 ms | 67 ms | 48 KiB |
| `/api/v1/watch/movies` | 26 ms | 30 ms | 64 KiB |
| `/api/v1/listen/home` | 137 ms | 215 ms | 117 KiB |
| `/api/v1/listen/items?kind=album` | 154 ms | 192 ms | 319 KiB |
| `/api/v1/listen/items?kind=track` | 254 ms | 291 ms | 566 KiB |
| `/api/v1/listen/artists` | 30 ms | 40 ms | 15 KiB |
| `/api/v1/read/home` | 43 ms | 48 ms | 105 KiB |
| `/api/v1/search?q=starlight` | 13 ms | 14 ms | 26 KiB |
| `/api/v1/car/browse?node=recent` | 29 ms | 31 ms | 25 KiB |

- Listen is slow because `enrich_summary` runs two queries per row (progress, then the kind's details): 200 rows on Listen home, up to 1,000 on a category page.
- The web app ships as one 1.98 MB script (602 KB gzipped). hls.js, pdf.js, the readers, Admin and the TV layout all load on first paint; nothing in `apps/web` uses `lazy()`.

**UX defects** (from the screenshots):
- `Dialog` draws a border around the panel, against `$ux` (the fill and backdrop define the edge). Phone flyouts can't be swiped down to close and don't move above the keyboard.
- Dashboard → Now playing: books and tracks get a film icon, and books show a `0:00` time.
- Read on phones: book titles truncate after about 12 characters ("Prism Samp…"); the two-column cards have room for two lines.
- Phone Now Playing: Cast sits alone on its own row under Sleep; the selects are solid black over the artwork's color.
- Dashboard tiles: "Time played" shows a bare `0` with no unit.
- An audiobook folder's `metadata.json` shows up in Pending as "discovered" and counts toward "3 pending" on every home page. The scanner reads it as the book's sidecar, but `DetectedKind` only knows `nfo`, `opf` and `lrc` as sidecars, so the file itself is filed as unknown.

**New features picked** (each checked absent in `apps/web`):
1. **Search** across Watch, Listen and Read with keyboard navigation. The worker has `GET /api/v1/search` and the client has `search()`, but nothing in the web app calls it.
2. **Seek-bar previews.** The worker already makes trickplay sprites and WebVTT cues (`generate_trickplay`) and puts their artifact IDs on item details; the player never shows them.
3. **Up Next.** When an episode ends (or its credits start), a countdown offers the next episode, with Cancel and Play now.
4. **Per-book speed and skip silence.** Speed is one global setting today; `audiobook_details.default_playback_rate` exists but nothing sets it. Skip silence doesn't exist.

Lower value, not picked: sidecar subtitle upload.

**Found in Cycle 1:** the scanner never files `.srt` / `.vtt` files next to a video as the item's subtitles. `DetectedKind::Subtitle` exists, but only primary files get a `media_files` row, so the subtitle lists in playback sessions and cast links are always empty on scanned libraries. Cycle 5 adds sidecar pickup before handing sidecars to mpv.

**Found in Cycle 2:** audio and books on S3 were never tag-read. The identifier only read tags from local files, so an encrypted MP3 upload stayed "unclassified audio" in Pending. It now reads them from a temp copy (decrypted if needed, deleted afterwards); `s3_ingest_test.rs` covers an encrypted MP3 filed from its ID3 tags and an encrypted PDF filed from its Info dictionary. Video on S3 still isn't probed at identification.

### Cycle 1: Custom Chromecast receiver
**Delivered:**
- `0011_cast_receiver.sql`. The receiver app ID is a worker setting (`PUT /api/v1/admin/settings/cast`, 8 hex characters) or `PRISM_CAST_APP_ID`; the setting wins. `GET /api/v1/cast/config` tells senders which receiver to launch. Unset means the Default Media Receiver and the Phase 4 behavior.
- `POST /api/v1/cast/links` takes `custom_receiver`. The link is `direct` when it's for Prism's receiver, the file is on S3 and it plays on a Chromecast as it is. `GET /api/v1/cast/direct/{token}` gives a direct link's presigned S3 URL, plus the file's key and PrismCrypt parameters when it's encrypted. The URL expires with the link or within two hours. Any other link gets `404`; an expired, revoked or kids-blocked one gets `401`.
- Cast links carry the item's sidecar subtitles as token-scoped WebVTT URLs (`/api/v1/cast/subtitles/{token}/{file_id}`, SRT converted).
- The receiver page at `/cast-receiver/` (built with the web app; a folder path now serves its `index.html`). Its LOAD hook asks for the direct link. It then plays the S3 URL, or for encrypted files a service-worker URL that decrypts the ranges the player asks for. `rangeServe` in `@prism/player` maps a byte range to PrismCrypt chunks, and `ReaderTransport` keeps a bounded chunk cache, so a long film doesn't fill the TV's memory. If the service worker isn't available, the receiver decrypts the whole file to a blob instead. On any lookup or decrypt error it plays the worker stream. On a CAF playback error it retries once from the worker. It reports each step to the sender over `urn:x-cast:art.arcane.prism`.
- Sender: `Cast` launches the configured app ID (re-pointing the Cast context when it changes), asks for a direct link only then, listens for the receiver's status and shows it in `CastActiveBar`, sends subtitles as text tracks with a subtitle select (`editTracksInfo`), shows Cast SDK errors by their description, and revokes the link if loading fails.
- Admin → Server → Integrations → Chromecast receiver: the receiver URL to register, with Copy, and the app ID (validated by the worker; Clear when it's set here, a note when the env var sets it).
- Audio tracks aren't sent: CAF switches audio only between the renditions of an HLS or DASH stream, and Prism's direct files are single progressive files.

**Verification:**
- `cast_receiver_test.rs` (MinIO): the app ID setting and env fallback, which links are direct (Prism's receiver on S3 only; never the Default Media Receiver, AirPlay or local files), the presigned URL and key for an encrypted file decrypting bit-exact, and `401` after revocation. `cast_test.rs`: subtitles come back as WebVTT with only the token, another item's subtitle is `404`, and revocation ends them.
- Vitest: `receiver.test.ts` drives the receiver with a stubbed `cast.framework` (LOAD rewrites, the service-worker path, the worker fallback, the one retry after a CAF error, status messages); `resolve.test.ts`, `rangeServe.test.ts`, `castTracks.test.ts` and `castSdk.test.ts` (Default Media Receiver without an app ID, re-pointing when it changes).
- `run_phase5_web_e2e.py` `cast_receiver`: the admin sets the app ID in the dialog (a bad one shows the worker's error). The sender (mocked sender SDK) launches it and gets a direct link. The worker's `/cast-receiver/` page runs in a second browser on a fake CAF shim (Google's SDK never loads) and plays the encrypted MinIO movie through its service worker. Ranged MinIO reads happen, the TV makes no worker media requests, and the dashboard's traffic for the library stays the same. The status shows in the sender's cast bar. A forced CAF error switches the TV to the worker stream, and the counter then moves, which shows it counts. Stop revokes the link. Clearing the app ID goes back to the Default Media Receiver with no direct delivery.
- Screenshots: the dialog and the cast bar with the receiver status (desktop and phone, light and dark) and the receiver page playing.

### Cycle 2: AirPlay
**Delivered:**
- AirPlay in Listen is owned by the player engine (`useAirPlay` in `usePlayerEngine`), so it survives collapsing Now Playing and follows the queue. Before, it lived in the sheet's cast controls and stopped when the sheet closed.
- iOS route picker: `showRoutePicker` in `@prism/mobile-native` opens an `AVRoutePickerView`. `getAudioRoute` and the `audioRouteChanged` event report the current output (`AudioRouteSummary` in `PrismNativeCore`), and the AirPlay button shows the receiver's name, including routes picked in Control Center. On iOS the phone keeps decoding, so no cast link is made.
- Now Playing: the web Media Session (title, artist, album, artwork, position, and play, pause, skip and seek handlers) in browsers and the desktop app; that's what Safari hands to an AirPlay receiver. The phone apps' `updateNowPlaying` now gets the artwork URL and album too. The video player publishes the film or episode the same way and gives the audio handlers back when it closes.
- Handoff both ways: when WebKit goes wireless, a local `blob:` or loopback source becomes a signed worker URL at the same position, after metadata loads (WebKit drops earlier seeks). When it ends, the local source comes back at the receiver's position. Each track gets its own link; the previous one is revoked when the queue moves on, and the last one when AirPlay ends.

**Verification:**
- Vitest: `airplay.test.ts` (which sources are local-only, the swap waiting for metadata, one live link at a time, revocation), `mediaSession.test.ts` (metadata, position, clearing, off in the phone apps, the handlers), `adapter.test.ts` (route methods on iOS only).
- Swift: `AudioRouteTests` (the built-in speaker, an AirPlay receiver, multi-room names, Bluetooth as external but not AirPlay, an unnamed output). The iOS Simulator build compiles the plugin with the route picker.
- `run_phase5_web_e2e.py` `airplay` (WebKit AirPlay mocked on the element): an encrypted MinIO track plays from a `blob:`, and the Media Session has its title, artist and album. The AirPlay button opens the picker. Going wireless swaps to a signed URL at 12 s that answers without a session. Collapsing Now Playing keeps it. Next track from the Media Session gets a new link and the old one returns `401`. Wireless off goes back to a `blob:` at 9 s and revokes the link.
- Regression: the Phase 4 `casting` section (AirPlay on a movie, Chromecast through the Default Media Receiver).
- Screenshots: Now Playing after AirPlay ends (desktop and phone, light and dark).
- Not tried: a real AirPlay receiver, and the route picker on a device. Both are Part B.

### Cycle 3: Car playback without the app
**Delivered:**
- `POST /api/v1/auth/companion`: a second session family for the caller's account and active profile. The car can't share the app's refresh token, because rotation would sign one of them out. The web layer mints it after sign-in and on a server, account or profile change (`linkCarAccount`, keyed `server|user|profile`) and hands it to the native side. Signing out of the app signs it out too.
- Android: `CarAuth` keeps it in its own Keystore-encrypted store and refreshes it, saving each rotation before the new token is used. When no web player is there to take a pick, `PrismCarService` switches its session to ExoPlayer (`CarNativePlayback`). Queue items carry `prism-car://item/<id>` URIs, and a resolving data source opens the playback session when an item loads. If the web player starts playing, it takes over again. Native playback gets its own foreground notification.
- iOS: the same `CarAuth` and `CarPlaybackClient` in `PrismNativeCore` (an actor, so overlapping refreshes share one request), credentials in a separate Keychain service, and `CarNativePlayer` (AVPlayer) behind the CarPlay scene. While it plays, it owns Now Playing and the remote commands. Up Next on the Now Playing template lists the queue, and errors show in an alert.
- Both: encrypted S3 is decrypted on the phone through the loopback decryptor (the offline vault copy when there is one). Worker streams also go through the loopback (`registerReader`), so each range request carries a fresh token; a long audiobook outlives a 15-minute access token. A pick resumes where the profile left off. Progress goes to `PUT /api/v1/progress/{item}` every 10 s and on every pause, skip, seek and track end. Kids limits hold because the car session is the profile's.
- Not done: files that need a transcode (HLS) don't play natively yet. The car shows "This file needs a transcode, which car playback doesn't do yet." The capabilities list every codec ExoPlayer and AVPlayer decode, so that's rare for audio.

**Verification:**
- `car_test.rs`: a Kids profile's companion session sees only the Kids tree. Its refresh rotates separately from the app's, signing it out leaves the app's session working, and a blank device or no token is refused.
- Android JVM tests (`CarPlaybackTest`, stand-in worker on 127.0.0.1): rotation saved, sign-out on a refused refresh, relinking signs out the old session, a worker stream played through the real loopback server with the token refreshed between ranges, encrypted S3 handed to the decryptor, transcodes refused, the progress body, and the progress timing. `assembleDebug` builds with Media3 ExoPlayer.
- Swift (`CarPlaybackTests`): the same cases, plus two overlapping callers sharing one refresh. The iOS Simulator build compiles the CarPlay scene with the native player.
- Vitest: `linkCarAccount` mints only when the key changes, and a Kids profile gets its own session.
- Not tried: a head unit, the Desktop Head Unit or the CarPlay Simulator (the entitlement isn't granted). That's Part B.

### Cycle 4: Background offline sync on phones
**Delivered:**
- One sync engine per platform: `OfflineSyncEngine` in `PrismNativeCore` (Swift) and in the Android plugin (Kotlin). It does what "Sync now" did in the web layer. It fetches `GET /api/v1/offline/plan?device_id=`, removes files the plan dropped, downloads the rest in plan order and reports holdings with `POST …/report`. Each download opens a playback session for that one file. Ciphertext comes from S3 in ranged slices into a `.part` file, gets decrypted into the vault, and the file is recorded in a JSON manifest next to it.
- Partial downloads resume. A run cut short keeps its ciphertext, and the next run asks for `bytes=<have>-`. A network or storage error is retried later. A file that can't be stored (not encrypted S3, or not enough free space for the ciphertext and the decrypted copy) fails with that reason and doesn't trigger a retry.
- Android: a unique periodic WorkManager job (`prism-offline-sync`, every 6 hours) with constraints from the settings: unmetered network for Wi-Fi only, charging if chosen, and storage not low. Exponential backoff starts at 1 minute. The job stops when WorkManager stops it.
- iOS: a `BGProcessingTask` (`art.arcane.prism.offline-sync`, registered in `AppDelegate`, listed in `BGTaskSchedulerPermittedIdentifiers`). It asks for network and, if chosen, external power. BGTaskScheduler can't wait for Wi-Fi, so "Only on Wi-Fi" is checked against the live `NWPathMonitor` path before each file and slice. A run on mobile data stops with "waiting for Wi-Fi" and tries again at the normal interval. Failed runs back off 1, 2, 4… minutes up to 6 hours. When the system ends the task, the run stops between slices and still reports. If the system refuses to schedule it, Settings shows why.
- Both run with the companion session from Cycle 3 (now named "CarPlay and offline sync" / "Android Auto and offline sync" in the session list), so a background run never rotates the app's own token. Signing out wipes the vault, the manifest and the partial downloads.
- Settings → Offline, on a phone, for this device: "Sync with the app closed" (off by default), then "Only on Wi-Fi" (on by default) and "Only while charging". The first row shows the last run ("Last synced 5 min ago", "Waiting for Wi-Fi", how many files didn't download). On phones, "Sync now" runs the same native engine. The web layer's vault manifest is handed over the first time, so files it already downloaded aren't fetched again.
- The storage budget stays on the worker: the plan is already cut to it. The device also checks its own free space before each file.

**Verification:**
- Swift (`OfflineSyncTests`, a stand-in worker and S3): downloads in plan order with progress and a report, removes what the plan dropped, keeps the partial download through a storage outage and resumes it with the right `Range`, stops between slices and still reports, refuses files without room or not on encrypted S3 without retrying, treats an unreachable plan as transient, adopts only manifest entries the vault has, and the schedule and backoff.
- Android JVM (`OfflineSyncTest`, stand-in worker on 127.0.0.1): the same engine cases and the WorkManager constraints that the settings map to. `assembleDebug` builds with WorkManager.
- Live temp worker (`run_phase5_web_e2e.py`, `offline_sync`): a phone's offline device gets a playlist rule over two encrypted S3 tracks in Docker MinIO, plus a companion session. `OfflineSyncLiveTests` runs the Swift engine against it. The first run is cut off after 128 KiB, the second resumes the ranged MinIO download, and the vault files match the uploaded bytes. The worker's device row shows both files held. Pausing the rule removes them on the next run, and the report shows nothing held.
- The same section loads Settings → Offline with a mocked phone platform. The switches send the right settings, and "Sync now" runs the native sync. Screenshots at phone and desktop widths, light and dark.
- Vitest: the mobile adapter's `offlineSync` bridge, including removing the progress listener. The iOS Simulator build includes the BGTask identifier and the `processing` background mode in the app's Info.plist.
- Not tried: the OS actually waking the job, on a phone, on real Wi-Fi and cellular. That's Part B.

### Cycle 5: libmpv engine
**Delivered:**
- Sidecar pickup (`sidecar_subs.rs`). After each scan, `.srt`, `.vtt`, `.ass` and `.ssa` files are filed as `media_files` rows with role `subtitle` under the item that plays the video they belong to. A subtitle belongs to a video in the same folder when its name starts with the video's name and the next character is `.`, `_`, ` ` or `-`: `Heat (1995).en.forced.srt`. Of several such videos, the longest name wins. A `Subs`, `Subtitles` or `Sub` folder belongs to the only video in the folder above it. The words after the video's name give the language (ISO 639-1, 639-2 or the English name; stored as the two-letter code) and the forced, SDH (`sdh`, `cc`, `hi`) and default flags. Rescans update the tags without adding rows. Image formats (`.sub`, `.sup`) are left alone.
- An uploaded `.srt` / `.vtt` / `.ass` joins its video the same way instead of becoming an "unknown" item of its own.
- Track labels come from the tags: "English", "French (Forced)", "English (SDH)", or the file name when the language isn't known. Playback sessions and cast links use the same labels. Subtitles sort after the playable files in an item's file list.
- `GET /api/v1/subtitles/{id}` now decrypts a sidecar on encrypted S3 (it served ciphertext before; the cast route already decrypted). The HTML5 player and the Cast receiver get only SRT (converted to WebVTT) and WebVTT. ASS goes to mpv only.
- mpv: `mpv_load` takes `subtitles` (URL, title, language). `MpvEngine` keeps them until mpv reports the file loaded, then adds each with `sub-add <url> auto <title> <lang>`, so they show in the subtitle select without being turned on. The URLs are the worker's subtitle URLs with the session token, the same ones the `<track>` elements use. A sidecar mpv can't read is reported as an `error` event, and `MpvStage` shows it above the controls while playback continues.
- Track switching, speed and volume were already in the mpv engine from Phase 4 Cycle 9 (`mpv_set_audio_track`, `mpv_set_subtitle_track`, `mpv_set_rate`, `mpv_set_volume` and the `MpvStage` selects). This cycle tests them again with a sidecar in the track list.
- mpv's picture inside the window: not tried. libmpv isn't installed on this Mac, and I didn't install it system-wide. The real loader error from `mpv_headless`: `Failed to load libmpv (libmpv.2.dylib: dlopen(libmpv.2.dylib, 0x0005): tried: 'libmpv.2.dylib' (no such file), … '/usr/lib/libmpv.2.dylib' (no such file, not in dyld cache); /opt/homebrew/lib/libmpv.2.dylib: dlopen(…) (no such file); /usr/local/lib/libmpv.2.dylib: dlopen(…) (no such file))`. The `NSView`-under-`WKWebView` path from Phase 4 stays on the deferred list.

**Verification:**
- `sidecar_subs` unit tests: same-folder names with language and flags, the longest video name winning, names that only share a prefix, `Subs/` under one video (and not under two), formats and labels.
- `sidecar_subtitles_test.rs` (real Postgres): a scan files `Heat (1995).en.srt` and `.fr.forced.srt` but not `.sup`. The session lists "English" and "French (Forced)", and the SRT is served as WebVTT. A rescan adds nothing, and `Subs/English.vtt` attaches to the only video above it. A cast link carries the same labels. With Docker MinIO: an encrypted upload of `Nebula Drift (2024).eng.sdh.srt` joins the uploaded movie instead of becoming an item, shows as "English (SDH)", and `GET /api/v1/subtitles/{id}` returns the decrypted WebVTT.
- `mpv_headless.rs`, with the C stand-in for libmpv: `sub-add` is refused until the file is loaded, as mpv does. The sidecar shows up as track 4 with its title, language and codec, not selected, and can be selected. A sidecar that fails gives its own `Broken didn't load: …` error. The real-libmpv test took its loader-error branch again (above).
- `run_phase5_web_e2e.py` `mpv_sidecars`: a local movie with an `.en.srt` and a `.fr.forced.vtt`. With the mpv engine (bridge mocked, as in Phase 4), `mpv_load` gets both as token URLs with labels and languages, and the SRT URL serves WebVTT. A sidecar error shows on the stage. Switching to HTML5 gives the same two `<track>` elements. The Cast receiver section still passes.
- Vitest: `createMpvPlayerEngine` forwards `subtitles` to the bridge. Clippy `-D warnings` on the workspace and the desktop crate.

### Cycle 6: Performance
**Delivered:**
- `enrich_summaries` builds a whole list of summary cards in two queries: one for the caller's progress (`list_progress_for_items`) and one `UNION ALL` over the album, track, audiobook, podcast episode, ebook, season and episode detail tables (`list_summary_details`). Before, each card cost two queries, and an item's children up to three. The fields are the same as before, and the output keeps the input order. When the same item sits on two shelves of one batch (Continue listening and Recent tracks), both copies get its fields.
- Converted: Listen home (all five shelves in one pass), Listen category pages, Read home, search, an item's children, Watch home's video podcasts, artist pages, playlists (manual and smart), play history, annotation export, and the car shelves.
- Search results now carry artist, author, show, format, season and episode numbers and progress, like every other list. Before they had none.
- Playlists, history, artist pages and the annotation export used to load each item and check its visibility one at a time. `Viewer::visible_items` does both for the whole list (`get_media_items`, `allowed_item_ids`).
- Web: the video player, the book readers (with pdf.js), Admin (with its library and user pages) and the TV layout are `lazy()` chunks (`lib/lazy.ts`). hls.js loads only when a stream is a transcode; direct play never fetches it. The player chunk (35 kB) is fetched while the browser is idle after sign-in, so Play and joining a watch party don't wait for it, even on a slow link. If a tab left open across a worker upgrade asks for a chunk the new build doesn't have, the page reloads once to pick up the new build.

**Numbers.** The probe (debug build, p50 over 25 runs). "Before" is a fresh run at the start of this cycle, so it differs a little from the Cycle 0 table:

| Endpoint | Before | After |
|---|---|---|
| `/api/v1/listen/home` | 108 ms | 73 ms |
| `/api/v1/listen/items?kind=album` | 134 ms | 28 ms |
| `/api/v1/listen/items?kind=track` | 234 ms | 47 ms |
| `/api/v1/read/home` | 44 ms | 24 ms |
| `/api/v1/car/browse?node=recent` | 27 ms | 10 ms |
| `/api/v1/car/browse?node=albums` | 26 ms | 9 ms |
| `/api/v1/search?q=starlight` | 13 ms | 14 ms (now with artist, author and progress) |
| `/api/v1/watch/home` | 49 ms | 52 ms (unchanged code) |

Listen home's remaining time is the artists shelf, the same query as `/api/v1/listen/artists` (29 ms).

The web build (minified / gzip):

| Chunk | Before | After |
|---|---|---|
| `main` (first paint) | 1,977 kB / 601 kB | 663 kB / 198 kB |
| `hls` (transcodes only) | in `main` | 599 kB / 187 kB |
| `BookReader` (with pdf.js) | in `main` | 597 kB / 184 kB |
| `AdminTab` | in `main` | 41 kB / 12 kB |
| `VideoPlayerModal` | in `main` | 35 kB / 12 kB |
| `TvApp` | in `main` | 18 kB / 6 kB |

**Verification:**
- `summary_enrichment_test.rs` (real Postgres) seeds one item of each kind with its details, plus progress on a track and a book. It checks every field on Listen home (each shelf, with the track on two of them), Read home (Currently reading, PDFs, no EPUBs), search, an album's, a show's and a season's children, and a manual playlist, whose entries keep their order.
- `cargo test -p prism-worker-lib` (every worker test, including the car, playlist, music shelf, reading, series and profile suites) and clippy `-D warnings`.
- The web E2Es that open each lazy screen pass on the split build: Phase 1 (video playback), Phase 2 (EPUB and PDF readers), Phase 3 (watch party with a member throttled to 6 KB/s, readers, Admin user and dashboard pages), Phase 4 (TV mode, comics, Admin metrics, casting, the mpv engine) and Phase 5 `cast_receiver` and `mpv_sidecars`. The watch party check is what caught the player chunk loading on join; the idle prefetch fixed it.
- Vitest (43) and `pnpm typecheck`.

### Cycle 7: UX fixes
**Delivered:**
- `Dialog` (`packages/ui/src/components/dialog.tsx`, `lib/hooks.ts`): removed the panel border so fill and backdrop define the edge. Phone flyouts show a top grabber, close on a downward swipe once the scroller is at the top (`useSwipeToClose`), and rise above the on-screen keyboard (`useKeyboardInset`). Long multi-field forms (`AddStorageDialog`, `UserDialog`, `CreatePlaylistDialog`, `NewProfileDialog`) set `dismissible={false}` so accidental taps or swipes cannot discard edits while Cancel, X and Escape still close them.
- Dashboard (`DashboardView.tsx`, `ColumnChart.tsx`): Now playing picks a kind-specific placeholder icon (`BookOpen`, `Disc3`, `Headphones`, `Mic`, `Tv`, `Film`) and shows `%` instead of `0:00` for books; the "Time played" tile always includes a unit (`0 min`); empty column charts show a single `0` baseline and an empty-range note instead of a fabricated scale.
- Read cards (`packages/ui/src/components/media.tsx`): book titles clamp to two lines (`line-clamp-2`) so narrow phone columns show more of the title.
- Phone Now Playing (`PlaybackSettings.tsx`, `field.tsx`): renders as a fragment so Cast shares the row with Sleep, and `Select quiet` drops its opaque fill over the artwork tint.
- Pending sidecars (`prism-core/src/types.rs`, `prism-db/src/repos/catalog.rs`): `metadata.json` and `.info.json` are classified as `sidecar` rather than `unknown`, and rescans reclassify older `unknown` rows so they no longer clutter Pending.
- Docs updated: `docs/UI.md`, `docs/CARD_TEXT.md`.

**Verification:**
- `crates/prism-worker-lib/tests/pending_sidecars_test.rs`: `metadata.json` and `.info.json` are filed as `sidecar`, stay out of `/api/v1/pending`, and older `unknown` rows are reclassified on rescan while genuine unknown files remain visible.
- `cargo clippy -p prism-core -p prism-db -p prism-worker-lib --tests -- -D warnings`, `pnpm typecheck`, `pnpm test`, `pnpm --filter @prism/web build`, `cargo build -p prism-worker`.
- `run_phase5_web_e2e.py` `ux_fixes`: borderless phone flyout swipe-to-close + keyboard inset, long-form non-dismissible check, two-line phone book titles, phone Now Playing Cast row + transparent selects, and Dashboard book icon / `%` / `0 min` / empty chart baseline. Screenshots inspected at phone and desktop widths in light and dark.

### Cycle 8: Search and seek-bar previews
**Delivered:**
- Global search (`features/search/SearchDialog.tsx`, `useSearch` in `lib/queries.ts`): opened from the header Search button or via `⌘K` / `Ctrl+K` / `/`. Queries `GET /api/v1/search` with scope filters (`All`, `Watch`, `Listen`, `Read`), groups results by mode as flat list tiles with artwork or kind icons and metadata, supports `ArrowUp` / `ArrowDown` / `Enter` / `Escape` keyboard navigation, opens detail pages or the book reader, and includes a quick-play button on playable video and audio items.
- Trickplay seek-bar previews (`packages/player/src/trickplay.ts`, `components/TrickplayPreview.tsx`): parses WebVTT `#xywh` sprite cues (`parseTrickplayVtt`, `findTrickplayCue`) from an item's `trickplay_vtt_artifact_id` and renders cropped `160×90` sprite frames with timestamp pills on hover/scrub across both the HTML5 video player (`TrickplayScrubBar`, with click and arrow-key seeking) and `MpvStage`.
- EPUB reader polish (`packages/player/src/readerTransport.ts`, `features/read/readers/epub/`): inlines archive-relative images (`<img>`, SVG `<image>`, CSS `url(...)`), parses EPUB 2 `toc.ncx` and `#fragment` anchors without highlighting sibling TOC entries, removes the chapter-change re-fetch loop, surfaces clear DRM/format errors, and renders one continuous surface with `BarBlur` progressive edge blur on both bars.

**Verification:**
- Vitest (`packages/player`): `trickplay.test.ts` (WebVTT timestamp and `#xywh` cue parsing, boundary clamping) and `readerTransport.test.ts` (inlined EPUB images, NCX `#fragment` TOC, missing-asset reporting, corrupt/DRM error messages).
- `pnpm typecheck`, `pnpm --filter @prism/player test`, `pnpm --filter @prism/web build`, `cargo build -p prism-worker`.
- `run_phase5_web_e2e.py` `search_and_trickplay`: `/` shortcut opens search, cross-mode Watch/Read grouping, `ArrowDown` + `Enter` opens `Comet Trail`, tab scope filtering, and hovering/clicking the trickplay scrub bar displays distinct `#xywh` sprite frames (`160,0,160,90` vs `160,90,160,90`) and seeks the video. Screenshots inspected in light and dark at desktop and phone widths.

### Cycle 9: Up Next, per-book speed and skip silence
**Delivered:**
- Up Next (`packages/player/src/upNext.ts`, `components/UpNextOverlay.tsx`, `VideoPlayerModal.tsx`): when an episode ends (or enters a `credits` marker), resolves the next episode in the season (or episode 1 of the next season via `findNextEpisode`) and floats a 10-second countdown card with artwork, `SxxExx · title`, `Play now` and `Cancel`. Works for both HTML5 and mpv playback and stays out of Watch Party and Cast sessions.
- Per-book speed and skip silence (`0012_user_item_prefs.sql`, `GET / PUT /api/v1/items/{id}/prefs`, `UserItemPrefsDto`, `@prism/api-client` regenerated): stores `playback_rate` (validated `0.5–3.0`, falling back to `audiobook_details.default_playback_rate`) and `skip_silence` per user and item, enforcing library access and kids-profile limits on the server.
- Skip silence engine (`packages/player/src/skipSilence.ts`, `lib/normalizer.ts`, `features/listen/player/usePlayerEngine.ts`, `PlaybackSettings.tsx`): taps an `AnalyserNode` onto `AudioNormalizer`'s shared `AudioContext`, computes RMS dBFS (`computeRmsDb`), and smoothly accelerates playback across sustained pauses (`SilenceSkipper` with hysteresis) without interrupting speech. Spoken-word items (`audiobook`, `podcast_episode`) load and persist their own speed and `Skip silence` toggle independently of music tracks and other books.

**Verification:**
- `crates/prism-worker-lib/tests/user_item_prefs_test.rs` (real Postgres): defaults, independent per-book persistence, partial updates preserving the other field, out-of-range speed rejection (`400`), per-user isolation, and Kids profile enforcement (`403`).
- Vitest (`packages/player`): `upNext.test.ts` (within-season ordering, cross-season rollover, series finale) and `skipSilence.test.ts` (RMS dB math, sustained-silence boost, hysteresis return on speech, reset on disable).
- `cargo clippy -p prism-protocol -p prism-db -p prism-worker-lib --tests -- -D warnings`, `pnpm typecheck`, `pnpm --filter @prism/player test`, `pnpm --filter @prism/web build`, `cargo build -p prism-worker`.
- `run_phase5_web_e2e.py` `up_next_and_audiobook_prefs`: credits marker on `Starbound S01E01` triggers the Up Next countdown for `Orbit` and `Play now` transitions directly into `S01E02`; two audiobooks (`Dune` at `1.75x` + Skip silence ON, `Neuromancer` at `1.25x` + Skip silence OFF) persist and restore independently across switches. Screenshots inspected in light and dark at desktop and phone widths.

### Cycle 10: Acceptance, docs and screenshots
**Delivered:**
- `tests/e2e/run_phase5_acceptance.sh`: chains `run_phase4_acceptance.sh` (which runs Phases 1–4, Android, iOS Simulator and Apple TV builds/tests), runs `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, runs the Phase 5 MinIO and Postgres worker suites (`cast_receiver_test`, `s3_ingest_test`, `sidecar_subtitles_test`, `summary_enrichment_test`, `pending_sidecars_test`, `user_item_prefs_test`), verifies `pnpm typecheck`, `pnpm test`, `@prism/web` build and iOS `Info.plist` CarPlay/BGTask entries, runs all seven sections of `tests/e2e/run_phase5_web_e2e.py`, and finishes with the `< 25 GiB` disk budget and cleanup audit.
- Docs updated: `docs/PHASE_5.md`, `docs/PLAN.md`, `docs/UI.md`, `docs/SERVER_ADMIN.md` and `docs/PHASE_4.md`.

**Verification:**
- Full un-skipped `bash tests/e2e/run_phase5_acceptance.sh` green end-to-end with clean Docker, process, disk and git-tree audit.
- Screenshots inspected across desktop and phone widths in light and dark schemes for every Phase 5 screen (Cast receiver dialog/bar, AirPlay Now Playing, phone background offline sync, borderless flyouts, Dashboard Now Playing, Read two-line titles, continuous edge-blurred EPUB reader, global search, trickplay previews, Up Next and per-audiobook speed/skip silence).

---

## 4. Deferred to Part B (after hardware testing)
- Everything in [PHASE_4.md §4](./PHASE_4.md#4-deferred-to-part-b-after-hardware-testing) that this phase doesn't replace.
- mpv's picture inside the desktop window and a real libmpv run (Cycle 5): libmpv isn't installed on this Mac, and loading it fails with the `dlopen` error quoted in Cycle 5.
- Background offline sync woken by the OS on a phone, on real Wi-Fi and cellular (Cycle 4).

---

## 5. Completion Checklist
- [x] **Cycle 0:** audit (four widths, both schemes, timing probe, bundle size) and this plan.
- [x] **Cycle 1:** custom Cast receiver decrypting on the device; configurable app ID.
- [x] **Cycle 2:** AirPlay from Listen, native route picker, Now Playing metadata, handoff.
- [x] **Cycle 3:** native car playback on Android Auto and CarPlay.
- [x] **Cycle 4:** WorkManager and BGTaskScheduler offline sync.
- [x] **Cycle 5:** libmpv sidecar subtitles, track switching, speed and volume.
- [x] **Cycle 6:** performance fixes with before/after numbers.
- [x] **Cycle 7:** UX fixes from the audit.
- [x] **Cycle 8:** search and seek-bar previews.
- [x] **Cycle 9:** Up Next, per-book speed and skip silence.
- [x] **Cycle 10:** `run_phase5_acceptance.sh` green, docs and screenshots.
