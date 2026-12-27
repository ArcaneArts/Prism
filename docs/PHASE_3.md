# Prism — Phase 3 Implementation Guide & Checklist

> **Scope (Part A):** The [PLAN.md §10 Phase 3](./PLAN.md#phase-3--social-rich-ux--power-user-polish) feature set on the **Rust worker** and the **shared web UI** (`@prism/web`, which the Tauri Desktop and Capacitor Mobile shells embed). Part A covers everything that can be built and proven **headlessly**, before real-device testing: Watch Together, playlists & smart playlists, history/stats, loudness normalization, highlights/bookmarks/notes, bookshelves & reading goals, intro/credits skip, collections & a version switcher, kids profiles, and opt-in AcoustID / keyframe hashing.
> **Part B (after device testing):** native Swift/Kotlin integrations that need real iOS/Android hardware (see §4).
> **Parent Blueprint:** [`docs/PLAN.md`](./PLAN.md) | **Prior Phases:** [`docs/PHASE_1.md`](./PHASE_1.md), [`docs/PHASE_2.md`](./PHASE_2.md)

---

## 1. Core Architectural Invariants (Carried Over & Extended)
1. **Real PostgreSQL everywhere.**
   - New tables live in `0003_phase3_social_polish.sql`; 0001 and 0002 are never edited.
   - Every repo is exercised by `crates/prism-db/tests/db_integration.rs` against both the managed embedded PostgreSQL subprocess and Docker `postgres:16-alpine`.
   - The Docker run gets its URL from `PRISM_TEST_EXTERNAL_PG_URL`, which the acceptance scripts export.
2. **The server is authoritative for Watch Together.**
   - The worker owns the room clock and the barrier epoch. Clients only report status and apply corrections.
   - Every start, resume and seek goes through a buffer barrier: no member starts until every active member reports ready for the current epoch.
   - Drift is corrected by nudging `playbackRate` (within ±5%). A hard re-seek happens only past a large bound.
   - The target is < 300 ms of spread between members.
3. **Server-side enforcement for kids profiles.** Rating ceilings and bitrate caps are applied in SQL and in the playback decision engine, never only in the UI. This covers catalog, search, home rows, playlists, collections, playback/transcode and Watch Party joins.
   - Ratings are ordered by `prism_rating_rank(text)`, with `prism_core::rating::rating_rank` as its parity-tested Rust mirror.
   - Episodes and seasons inherit their show's rating through the `media_item_effective_ratings` view.
4. **Direct encrypted S3 keeps priority, with 0 worker media bytes.**
   - Watch Party members on encrypted S3 media still use `DeliveryMode::S3Direct`: the room syncs positions, never bytes.
   - Analysis jobs (R128, intro fingerprints, Chromaprint, keyframe hashes) decrypt encrypted objects in memory or worker temp only, and never write plaintext back to S3.
5. **Non-destructive analysis.** Fingerprinting, hashing, loudness and intro detection only read sources. Inode, size and mtime are asserted unchanged.
6. **Opt-in identification helpers.** AcoustID and keyframe hashing are off by default (`worker_config.feature_settings`). The AcoustID base URL is configurable, and tests use a local mock.
7. **Headless, offline and clean.**
   - No visible browsers, Simulator or emulators.
   - Mock TMDB (including collections), MusicBrainz, OpenLibrary and AcoustID.
   - `.prism-test-data/` targets < 5 GB with a 25 GB hard cap.
   - Every `prism-test-*` container, volume, network and process is removed after each run.

---

## 2. Data Model (`0003_phase3_social_polish.sql`)
| Area | Tables / objects |
|---|---|
| Parental profiles | `user_profiles`, `sessions.active_profile_id`, `prism_rating_rank()`, `media_item_effective_ratings` view |
| Watch Together | `watch_party_rooms` (versioned state snapshot), `watch_party_members` (presence/role), `watch_party_events` (control + chat/reaction log) |
| Playlists | `playlists` (manual / smart with `smart_rules` JSONB, sort, limit; private/shared/public), `playlist_items`, `playlist_collaborators`, `user_item_ratings` |
| History & stats | `play_history` (played ms, pages read, completion, context) |
| Loudness | `loudness_analysis` (ReplayGain tags or pure-Rust EBU R128) |
| Reader polish | `annotations` (EPUB CFI ranges, PDF page + rects, audio timestamps; soft-delete tombstones for sync), `bookshelves`, `bookshelf_items`, `reading_goals` |
| Watch polish | `collections`, `collection_items` (manual + TMDB auto-grouped), `media_markers` (intro/credits/recap/preview from chapter, fingerprint or manual sources) |
| Identification | `media_fingerprints` (chromaprint, keyframe dHash/pHash, intro audio), `identify_suggestions`, `worker_config.feature_settings` |

The Smart Playlist rule model (`prism_core::smart`) has these parts:
- **Fields:** title, genre, artist, album, year, added_days_ago, last_played_days_ago, play_count, rating, favorite, duration_ms and kind.
- **Operators:** is, is_not, contains, not_contains, starts_with, gt, gte, lt, lte and between.
- **Grouping and output:** nested AND/OR groups (max depth 4, max 64 rules), a sort and a limit.

Rules compile to parameterized SQL in `prism-db` and are evaluated server-side.

---

## 3. Execution Cycles (Part A, 1–9)

### Cycle 1: Plan doc, schema & protocol foundations
- This document and migration 0003.
- prism-db repo modules: `profiles`, `watch_party`, `playlists`, `reading`, `collections`, `markers`, `fingerprints`.
- prism-core rating ranks, the smart-rule model and the new `JobType`s.
- prism-protocol DTOs (`phase3.rs`) and the Watch Party REST + WebSocket protocol (`watch_party.rs`).
- OpenAPI registration and regenerated TypeScript types.
- **Verification:** `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (embedded + Docker PG16 parity, including SQL/Rust rating-rank parity), `pnpm generate:api && pnpm typecheck`.

### Cycle 2: Watch Together server engine
- A pure-Rust room state machine covering members, host vs open control, the authoritative clock, buffer barriers, seek → re-barrier, and drift computation, with property tests.
- WS endpoint plus REST create/join/leave.
- Permission checks for library access and profile rating ceilings.
- **Verification:** unit and property tests, plus WS integration tests with 3 simulated members under injected latency and buffering delays. They assert no early start and correction convergence under 300 ms.
- **Delivered:**
  - The pure engine lives in `crates/prism-worker-lib/src/watch_party/engine.rs`.
    - Barrier epochs; a common start anchor `start_lead_ms` (400 ms) in the future.
    - Correction: ±5% rate nudges over a 1.5 s horizon, a 40 ms deadband, and a hard seek past 2.5 s.
    - A stall triggers a re-barrier, and a barrier times out after 30 s.
    - Host-only vs open control, and host hand-off.
  - The hub and ticker in `watch_party/mod.rs` provide ordered per-room fan-out and Postgres snapshots that are versioned and never regress.
  - Routes in `routes/watch_party.rs`: `POST/GET /api/v1/watch-party`, `POST /watch-party/join`, `GET/DELETE /watch-party/{id}`, `POST /watch-party/{id}/leave`, and `GET /watch-party/{id}/ws?token=`.
  - Library access and kids-profile rating ceilings are enforced on both create and join.
  - Property tests:
    - Safety invariants over 512 random op sequences: no start before every connected member is ready, versions are monotonic, control permissions hold, and positions stay in bounds.
    - Drift convergence under latency and jitter.
  - `tests/watch_party_test.rs` runs 3 members with 15/110/240 ms latency, 60/450/1600 ms buffering, ±4 s clock skew, and a 260 ms decoder start error.
    - It proves barrier gating on play and seek, a measured spread of about 30–40 ms (well under 300 ms) with nudges only, a hard seek after a 6 s jump, open-mode pause, chat fan-out, persistence, host hand-off, and kids/library enforcement.

### Cycle 3: Watch Together web client + multi-context Playwright
- A `packages/player` sync controller: clock offset, rate nudge, and hard seek past the bound.
- Watch Party UI in `VideoPlayerModal`: create/invite/join, members, buffering indicator, host controls, and minimal chat/reactions.
- **Verification:**
  - Vitest coverage of the controller.
  - Playwright with 2–3 browser contexts asserting < 300 ms spread after play, pause and seek.
  - A CDP-throttled member to prove barrier gating.
  - A direct encrypted-S3 movie with 0 worker media bytes.
- **Delivered:**
  - `packages/player/src/watchParty.ts`: `WatchPartySyncController` plus `htmlMediaAdapter`.
    - NTP-style clock offset (best-RTT sample of a 6-ping burst, refreshed every 5 s).
    - Barrier following: pause, seek, and a `ready` ack once `readyState ≥ 3` at the barrier frame. A seek lost before the media loaded is retried.
    - Playback starts exactly at the shared anchor. A late joiner waits for data, then starts at the live position.
    - Reports go out every 500 ms. Server rate nudges are applied, and hard seeks are re-derived from the live projection. A stall past 1.2 s asks the room to re-barrier.
    - Autoplay blocking is surfaced as a "tap to join" button.
  - Vitest (`watchParty.test.ts`, 10 cases) on a deterministic fake media element and clock.
  - `apps/web`:
    - `useWatchParty` runs the socket with reconnect/backoff and a 50 ms tick.
    - `WatchPartyPanel` shows the invite code, status, waiting-for list, member presence and drift, shared play/pause/seek, the host's open-controls toggle, chat/reactions, and leave/end.
    - The **Watch Together** button lives in `VideoPlayerModal`, and the invite-code join is in the Watch tab.
    - In party mode, native controls and autoplay are disabled so only the room drives playback.
  - `tests/e2e/run_phase3_web_e2e.py` drives three headless contexts (Alice host, Bob, Carol) against a live worker and Docker MinIO with a VP9/Opus WebM fixture.
    - With Carol CDP-throttled (1.5 s latency, 6 KiB/s), the room stays `buffering`, waiting for Carol, for 3 s while Alice and Bob hold the barrier frame.
    - After play, pause, seek-while-paused and live seek, the spread is about 5–35 ms (limit 300 ms).
    - It also covers open-control pause by a member, chat and reactions.
    - On the direct encrypted-S3 copy (uploaded via Import All), two members sync at about 30 ms with 0 worker media requests.

### Cycle 4: Playlists, smart playlists, history/stats & loudness
- CRUD, collaborators, Postgres rule evaluation, play-history recording, and stats.
- A pure-Rust R128 background job and the ReplayGain preference (track/album/off).
- Listen UI: playlists, rule builder, add-to-playlist, stats, and Web Audio gain normalization. Lyrics keep working.
- **Verification:** rule SQL on fixtures, R128 within ±0.5 LU on synthetic tones, Vitest, and Playwright.
- **Delivered:**
  - `prism-db`:
    - `repos/smart.rs` compiles a nested AND/OR rule tree into parameterized SQL. Fields cover title/artist/album/genre (own or parent tags), kind, year, added and last-played age, play count, per-user rating, duration and favorite, with ten sort orders and a limit. User libraries and rating restrictions are always applied.
    - `enqueue_job_unless_pending` dedupes background jobs.
    - User preferences are merged as JSONB.
  - `prism-media/src/loudness.rs`: EBU R128 integrated loudness, loudness range and true peak via the pure-Rust `ebur128` crate on symphonia-decoded PCM. ReplayGain 2.0 gain is -18 LUFS minus integrated loudness.
  - `prism-worker-lib`:
    - `analysis.rs` adds an `analyze_loudness` job, queued after music ingest and by an admin "analyze missing" sweep.
      - Encrypted-S3 sources are decrypted chunk by chunk into a worker-local temp file that is deleted on drop. Plaintext never goes back to S3, and local sources are only opened read-only.
      - `read_file_range` is now shared with `stream_file`.
    - `routes/playlists.rs`:
      - Playlist CRUD for manual and smart playlists, plus smart preview, add/remove/reorder, and collaborators (view or edit). Only the owner can rename, change visibility or delete.
      - Per-user item ratings.
      - Play history: progress deltas of 120 s or less count as listening (seeks don't), and sessions within 10 min merge.
      - Listening stats (week/month/year/all).
      - Item loudness, with ReplayGain tags preferred over R128.
      - Playback normalization preference (track/album/off).
  - `packages/player/src/loudness.ts`: `normalizationGainDb` (album falls back to track; boosts are capped at +15 dB and limited so true peak stays at or below -1 dBTP), with Vitest coverage.
  - `apps/web`:
    - The Listen tab gains a **Playlists** view (create manual/smart, `SmartRuleBuilder` with live preview, play all, reorder, remove, share with a user, visibility, delete), an add-to-playlist menu on track rows, and a **Stats** view (minutes, plays, top artists and tracks, recent history).
    - `AudioNormalizer` routes the persistent `<audio>` through a Web Audio `GainNode`. When the source can't be CORS-tapped (the native loopback decryptor), it falls back to element volume, which can only attenuate.
    - The Now Playing sheet has a Normalization (track/album/off) selector.
  - **Tests:**
    - The db integration suite checks smart-rule SQL on fixtures: genre via parent, AND/OR/nested/negation, last played, added, rating, duration with limit, kind, restrictions and library scoping. It passes on embedded PG and Docker PG16.
    - `playlists_loudness_test.rs` measures -14 and -30 dBFS tones within ±0.5 LU with unchanged source inodes, and covers collaboration permissions, smart playlists over ratings, history merge, stats and preferences.
    - Its MinIO branch measures an encrypted upload at -20 LUFS and checks that the bucket holds only ciphertext, the temp dir is emptied, and the job is deduped.
  - `tests/e2e/run_phase3_web_e2e.py` (section C) checks:
    - R128 on untagged FLAC tones within ±0.5 LU, with ReplayGain tags taking precedence.
    - A manual playlist built through add-to-playlist, reordered and shared; Bob's collaborative removal shows up for Alice.
    - A smart playlist built in the rule builder with preview.
    - The quiet tone is boosted +12 dB through the Web Audio path, and toggling off/track persists.
    - History and stats are recorded from real playback.
    - The Phase 2 web E2E (synced `.lrc` lyrics, encrypted FLAC) still passes.

### Cycle 5: Highlights, bookmarks, notes, bookshelves, goals & series
- EPUB CFI-range highlights, PDF page/rect highlights, audiobook bookmarks, and a notes editor.
- Markdown export, bookshelves, reading goals, and series progress.
- **Verification:** Rust tests, Vitest for CFI serialization and Markdown export, and Playwright cross-context sync.
- **Delivered:**
  - `prism-protocol/src/annotations_md.rs`: canonical reading order for annotations (EPUB by numeric CFI key, PDF by page then top-left, audio by timestamp) and the Markdown export, covering one title or the whole library.
    - The TypeScript twin, `packages/player/src/annotationsMarkdown.ts`, is pinned to the same golden fixture (`tests/fixtures/annotations/`), so a client-side export matches the worker's byte for byte.
  - `prism-worker-lib/src/routes/reading.rs`:
    - Annotation CRUD with locator validation per item kind:
      - CFI structure checks.
      - PDF rects normalized to 0..1.
      - Timestamp ranges on audio/video only.
      - Colors limited to safe tokens.
    - Annotations are private per user, and items are hidden without library access.
    - Incremental sync with `since` returns edits and tombstones; the cursor overlaps by 2 s so late commits aren't missed. `AnnotationsChanged` events are emitted.
    - Markdown export as a `text/markdown` attachment, per item and per library.
    - Private bookshelves: CRUD, case-insensitive duplicate names return 409, and shelf items are filtered by visibility.
    - Reading goals (books/pages/minutes per day/week/month/year) with live progress.
    - Series progress (completed and in-progress counts, plus the next unread entry by series index).
    - Reading-session logging, capped at 15 min / 500 pages per report and merged into play history.
  - `packages/player/src/epubCfi.ts`: range CFIs generated from a DOM selection and resolved back onto the rendered `<body>`.
    - It follows EPUB step rules (elements even, text slots odd) and spans split text nodes.
    - It is DOM-agnostic, so Vitest can test it with fake trees.
  - `apps/web`:
    - **EPUB reader:** selection toolbar (four colors, plus "Note"); highlights drawn as an overlay that never mutates the chapter DOM, so other CFIs stay valid; chapter bookmarks; and a synced notes panel with a Markdown editor, jump-to, delete and `.md` download.
    - **PDF reader:** a pdf.js text layer for real selection, highlights stored as normalized page rects, page bookmarks and the same panel.
    - **Now Playing:** timestamp bookmarks and notes for audiobooks and podcasts.
    - **Read tab:** goals with progress bars, series progress with "Next: …", bookshelves (create, add from book cards, filter, remove, delete), and "Export all notes".
    - **Readers:** visible reading time, pages and completion are reported so goals update.
  - **Tests:**
    - `reading_annotations_test.rs` covers:
      - Validation matrix, per-user isolation, CFI ordering.
      - `since` deltas with tombstones; export equals the shared renderer.
      - Shelves (409, privacy), goals driven by sessions, series progress per user.
      - Unchanged source inodes.
    - Vitest covers CFI round-trips (inline elements, split text, element-container boundaries, assertions) and golden Markdown parity.
    - `run_phase3_web_e2e.py` section D uses two browser contexts for one user (two devices):
      - A highlight made on one device appears on the other; the note, edit, delete and bookmark changes sync both ways.
      - The in-browser Markdown download equals the worker export.
      - A PDF text-layer highlight lands on the expected rect and syncs.
      - An audiobook bookmark is placed at the playback time.
      - Shelves, goals (books 1, pages 2), series 1/3 with "Next" opening the sequel, and the library export are checked through the UI.

### Cycle 6: Intro/credits skip
- Synthetic season fixtures: a shared intro at varying offsets, a shared credits tail, and a chaptered file.
- A worker job that tries chapter markers first, then cross-episode audio-fingerprint alignment.
- Markers in DTOs, Skip Intro/Credits buttons, and an auto-skip setting.
- **Verification:** ±1 s accuracy on fixtures, a Playwright check of the skip button, and the inode snapshot.
- **Delivered:**
  - `tests/fixtures/generate_intro_fixtures.sh` writes the synthetic season plus `ground_truth.json`:
    - Season 1: three 80 s VP9/Opus episodes. Each has one identical 20 s theme at 5 s, 12.25 s and 0.75 s (deliberately off the analysis hop grid), unique noise elsewhere, and the same 15 s credits tail.
    - Season 2: one episode with container chapters "Previously on…", "Intro", "The Story" and "End Credits".
    - Every episode gets a Kodi `.nfo`.
  - `prism-media/src/intro.rs`:
    - Audio prints: 8 kHz mono PCM decoded by FFmpeg (read-only), 64 ms hop, 33 log bands from 300 Hz to 3 kHz, and 32-bit Haitsma–Kalker sub-fingerprints with silence gating.
    - Alignment: offset voting on an inverted index (exact matches plus 1-bit flips), then diagonal-run verification (≤ 10 bit errors, gaps ≤ 6 frames, ≥ 10 s).
    - Season consensus takes the median of each episode's pairwise ranges.
    - Chapter titles are classified as intro, credits, recap or preview.
  - `prism-worker-lib/src/markers.rs`: one debounced `detect_intro_credits` job per season (or per movie), queued when an episode or movie is identified. `jobs::enqueue_debounced_job` coalesces a season arriving episode by episode.
    - Chapter markers come first, with confidence 1.0.
    - Head and tail prints are cached in `media_fingerprints` (`intro_audio`), so re-detection skips decoding.
    - Fingerprint ranges are kept only if plausible: intros of 10–180 s; credits snapped to the file end when within 5 s.
    - Each run emits `MarkersUpdated`.
  - Markers API and DTOs:
    - Endpoints: `GET /items/{id}/markers` (requires visibility), admin `PUT`/`DELETE /items/{id}/markers/{type}` for manual overrides (manual > chapter > fingerprint), and admin `POST /items/{id}/markers/detect`.
    - `PlaybackSessionResponse.markers` carries the effective ranges.
  - Episode `.nfo` handling fix: `<title>` is now the episode title. The series comes from `<showtitle>` or the parsed folder/file name; previously each episode's title became a separate series.
  - Web player (`SkipMarkerOverlay.tsx`):
    - Skip Intro / Credits / Recap buttons appear while playback is inside a range and seek to its end.
    - The "Auto-skip intro/credits" toggles are stored server-side in playback preferences. They update optimistically and skip each range once per playback.
    - The overlay is hidden in Watch Party rooms, which follow the room clock.
  - Tests:
    - `intro_credits_test.rs`: season-1 intros and credits come from cross-episode alignment, and S02E01's intro, credits and recap come from chapters, all within ±1 s of ground truth. Also covers playback-session markers, manual override and removal, admin-only writes, re-detection from cached prints, and an unchanged inode snapshot.
    - Phase 3 E2E Section E: detection is checked against ground truth before the timing-sensitive Watch Party sections. Skip Intro appears inside the intro of S01E02 and lands on the intro end (±1.5 s); Skip Credits jumps to the end; auto-skip jumps S01E01 past its intro with no click; the source tree is unchanged.

### Cycle 7: Collections, version switcher & kids profiles
- Collections CRUD, TMDB auto-grouping (mocked), a Collections row, and a version switcher.
- Profiles with a rating ceiling, bitrate cap and PIN, plus a profile switcher.
- Server-side enforcement everywhere.
- **Verification:**
  - Rust authorization tests: a kids profile can't list, search or play over-rating items through any endpoint.
  - Playwright check that switching profile hides restricted items.
- **Delivered:**
  - Content ratings are now populated:
    - TMDB movie certifications (`release_dates`, US preferred, else the first non-empty one) and TV `content_ratings`.
    - `.nfo` `<mpaa>` values (`US:`/`Rated` prefixes stripped).
    - Episodes and seasons inherit their show's rating through `media_item_effective_ratings`.
  - Server-side enforcement (`profiles::visibility_predicate`, applied in SQL so LIMITed home rows are never starved):
    - Covered paths: library listings, search, the Watch/Listen/Read home rows and continue rows, series/season children, item detail, byte-range stream, subtitles, progress writes, playback sessions, markers, annotations, collections, and Watch Party create/join.
    - Restricted titles return 404 (Watch Party returns 403), so their existence isn't confirmed.
    - The pending queue is hidden from restricted profiles.
    - The bitrate cap is the stricter of the account cap and the profile cap. A file over the cap is transcoded to fit, and the decision reason says "transcoding to fit the N kbps bitrate cap".
  - Profiles API (`routes/profiles.rs`):
    - Endpoints: list/create/update/delete, `select`, and `GET /me/restrictions`.
    - Kids profiles require a rating ceiling and hide unrated titles by default.
    - PINs are 4–8 digits, hashed with Argon2id via the new `prism_crypto::password::hash_secret`.
    - Switching:
      - Into a profile that has a PIN: the PIN or the account password.
      - Out of a restricted profile otherwise: the account password.
      - The active profile survives token refresh.
    - Sub-profiles cannot use admin endpoints, manage profiles, or edit collections.
  - Collections (`routes/collections.rs`, `collections.rs`):
    - Manual collections: full CRUD plus item add/remove. Admin-created and TMDB collections are shared; other users' collections are private. Writes are limited to the owner or an admin; TMDB collections are admin-only.
    - TMDB `belongs_to_collection` auto-grouping caches the collection poster, behind the `tmdb_collection_grouping_enabled` flag (default on).
    - Item counts and contents are filtered per viewer, and empty collections are hidden.
    - `WatchHomeResponse.collections` feeds a Collections row.
  - Versions:
    - A second automatically identified file of an automatically identified movie in the same library becomes a `version` file of that item. Manual and pre-identified items are left as curated.
    - Labels come from a ` - Label` filename suffix or the resolution.
    - Playback accepts only primary/version files.
    - Upload completion reports the surviving item id.
  - Episode `.nfo` `<mpaa>` support and the `<showtitle>` series name (from Cycle 6) feed the same rating path.
  - Web:
    - `ProfileSwitcher`: profile menu, PIN/password unlock dialog, and a "Manage profiles" dialog with rating, bitrate and PIN fields. Dialogs are portaled out of the header, whose backdrop filter would otherwise contain fixed overlays.
    - Switching profiles resets the query cache and stops audio.
    - Pending, Import and Admin tabs are hidden on sub-profiles.
    - Watch tab: a Collections row with a detail sheet and a "New collection" dialog.
    - Video player: a version picker (re-negotiates the session at the current position). The delivery badge exposes the decision reason.
  - Tests:
    - `profiles_collections_test.rs`: every listing, search, home, detail, children, stream, playback, progress, markers, annotations and Watch Party path checked under a kids profile; bitrate-capped transcode; admin and profile-management lockout; PIN/password switching; refresh persistence; TMDB and manual collections with privacy and permissions; version merge and per-version playback.
    - Phase 3 E2E Section F runs the same flow in the UI: TMDB collection row, manual collection, version switch (640 → 160 px), and creating and switching to a kids profile. Restricted titles, series and admin tabs disappear, search and detail return 404 server-side, the 2 Mbps version is transcoded under the 500 kbps cap, and returning to the main profile requires the password.

### Cycle 8: Opt-in AcoustID & keyframe hashing
- Pure-Rust Chromaprint-compatible fingerprints plus an AcoustID client (configurable URL, mocked).
- Keyframe extraction with dHash/pHash.
- An admin toggle, and candidates shown in the Pending Identify modal.
- **Verification:** fingerprint stability across re-encodes, Hamming-distance separation, a mock AcoustID lookup, a Playwright Pending → Identify flow, and the inode check.
- **Delivered:**
  - `prism_media::acoustid`:
    - Audio is decoded with `symphonia` (first 120 s, like `fpcalc`) and fingerprinted with `rusty-chromaprint` (`TEST2`, the AcoustID algorithm).
    - Compressed base64url encode/decode compatible with `chromaprint_encode_fingerprint` (round-trip tested).
    - An aligned bit-similarity score.
    - `AcoustIdClient` (`POST /v2/lookup`, configurable base URL, API errors surfaced).
    - A `prism-fpcalc` example prints the fingerprint as JSON.
  - `prism_media::keyframes`:
    - 16 frames are sampled at fixed runtime fractions (5–95 %) with FFmpeg seeks, as 32×32 grayscale.
    - Each frame gets a 64-bit dHash and a 64-bit pHash (DCT). Flat (black/fade) frames are skipped.
    - Frames are compared position-aligned (±3 %) with a 12-bit per-frame bound.
  - Worker (`fingerprinting.rs`, `routes/fingerprints.rs`):
    - Admin feature settings at `GET/PUT /admin/settings/features`:
      - AcoustID and keyframe hashing are off by default; intro detection, loudness analysis and TMDB collection grouping default on, and those three flags are now honoured.
      - The AcoustID key is never echoed back.
      - Enabling either helper backfills the library. `POST /admin/fingerprints/analyze` queues one object or the whole library.
    - `fingerprint_audio` job:
      - With AcoustID on, untagged music (no title, artist or album-artist tags) stays playable but is flagged into Pending.
      - The job fingerprints the file, stores it in `media_fingerprints` (reused on retry), looks it up, and records recordings as suggestions.
      - Backfill re-reads tags, so tagged music is never sent.
    - `hash_keyframes` job:
      - Hashes every video.
      - Matching is symmetric: a pending video is compared with identified ones, and a newly identified video with pending ones, so arrival order does not matter.
      - Only items with a TMDB id are suggested, for movies and episodes.
    - Suggestion endpoints:
      - `GET /pending/{object}/suggestions` lists suggestions with `analysis_pending`.
      - `POST …/suggestions/{id}/apply` runs a manual identification (AcoustID also sets artist/album) and clears the rest; it needs write access.
      - Pending rows carry `suggestion_count`.
      - Restricted profiles get 404.
  - Web:
    - Admin "Analysis & identification helpers" card: toggles, AcoustID key and base URL, "Analyze library now".
    - Pending shows a match-count badge and offers Identify for audio too.
    - The Identify modal lists fingerprint matches (confidence, evidence, artist/album) above the manual search and polls while analysis runs.
  - Tests:
    - `prism-media/tests/fingerprint_test.rs`:
      - MP3 96k, AAC 64k and 22 kHz mono MP3 re-encodes score ≥ 0.85 (measured 0.92–0.96). Lossless decoding is identical. Different audio scores 0.61.
      - A VP9 176×132 re-encode matches 16/16 keyframes (mean pHash 0.25 bits); a different video matches 0/16 (pHash 31 bits).
      - The AcoustID mock decodes and compares the submitted fingerprint and rejects a bad key.
    - `fingerprint_identify_test.rs` (live worker, mock TMDB and AcoustID):
      - Off by default (no jobs, no lookups); admin-only settings.
      - Backfill on enable; the keyframe suggestion is Glacier Run and never the different film; the AcoustID suggestion comes with artist/album.
      - A titled track is left alone; read-only users get 403 on apply.
      - Apply identifies both files.
      - A copy and its reference arriving in the same scan still match.
      - Disabling stops analysis.
      - Source inode/size/mtime are unchanged.
    - Phase 3 E2E Section G:
      - Alice enables both helpers in the admin UI.
      - The re-encoded `VID_0042.webm` and untagged `track01.mp3` get badges in Pending.
      - Both are identified from the Identify modal's suggestions. The Python AcoustID mock strictly decodes the Chromaprint and compares it with a `prism-fpcalc` reference.
      - The source snapshot includes the new fixtures.

### Added between cycles: cloud-only files (iCloud Drive & other File Providers)
- **Request:** scanning a synced folder such as iCloud Drive must not download its cloud-only files. Prism catalogs them anyway, downloading one file at a time only when its contents are needed and removing the download afterwards.
- **Delivered:**
  - `prism_storage::cloud` (macOS):
    - Placeholders are detected from `SF_DATALESS` (metadata only, so the check never downloads).
    - Downloads use `startDownloadingUbiquitousItemAtURL` and poll until the file is local, so the wait can be cancelled.
    - Downloads are removed with `evictUbiquitousItemAtURL` (Finder's "Remove Download"). On other platforms nothing is a placeholder.
    - `examples/prism-cloudfile` inspects, downloads or evicts files the same way.
  - `crates/prism-worker-lib/src/cloud_files.rs`, with a second job loop (the **cloud lane**):
    - The main queue never downloads. A cloud-only video is identified from its filename or `.nfo` right away. Work that needs a file's contents returns `NeedsCloudDownload`, and the job moves to the cloud lane (`payload.cloud_lane`).
    - The cloud lane takes one job at a time: download, then probe, hashes and trickplay. While the file is local it also caches the intro chapters and prints and runs the file's queued loudness, AcoustID and keyframe jobs, so each file is downloaded once. Then it evicts the file.
    - Downloads are reference-counted, so a job that starts reading a downloaded file is never cut off by the eviction.
    - Files that were already downloaded are analyzed in place and never evicted. On shutdown an in-flight download job is requeued. At startup, jobs left `running` by a crash are requeued.
  - Intro detection caches each file's chapters (in `media_fingerprints.encoded` of the `intro_audio` row), so a cached episode never needs its file again. A cloud deferral is passed up instead of being logged and dropped.
  - Scans treat local versions (`size:mtime_ns`) within 1 ms as unchanged. iCloud hands back mtimes with sub-microsecond jitter after a download and eviction, which would otherwise re-probe (and re-download) the whole library on every rescan.
- **Verification:**
  - `cloud_files_test` (opt-in: `PRISM_TEST_CLOUD_DIR` = a folder in iCloud Drive) runs on real iCloud:
    - Three evicted movies plus one downloaded movie are identified by name with no download.
    - The cloud lane then probes every file and caches the intro prints and keyframe hashes, with at most one file local at a time and each file downloaded exactly once.
    - All three end cloud-only again; the downloaded movie is never evicted.
    - Size and mtime are unchanged (to 1 ms), and a rescan queues nothing and downloads nothing.
  - Unit tests cover the version comparison.
  - The E2E harnesses now wait for MinIO `/minio/health/ready` and retry bucket creation on 503.

### Added between cycles: desktop dev loop & tray worker management
- **`pnpm dev`:** builds and runs the standalone worker (data in `.prism-dev/`) plus Vite. Ctrl+C stops both cleanly.
- **`pnpm devtop`:** the same, except it builds and opens the Tauri desktop app instead of the standalone worker.
  - The app runs the worker inside itself, on the same `.prism-dev/` data via `PRISM_WORKER_DATA_DIR`.
  - Its window shows the Vite dev server, so web edits hot-reload.
  - `PRISM_DESKTOP_TRAY=1` starts it in the tray only.
- **API keys in `.env`:** both read a gitignored `.env` at the repo root (template: `.env.example`).
  - On every start the worker stores `PRISM_TMDB_API_KEY` and `PRISM_ACOUSTID_API_KEY` as if they were saved in Settings, so a fresh data dir starts with them.
  - A key that's blank or missing leaves the stored one alone. A new AcoustID key also turns AcoustID on.
- **Tray menu** (a left or right click opens it):
  - Live status lines: the worker address and job counts, including jobs waiting for a cloud download and recent failures.
  - Open Prism, Worker Admin… and Pending Files…, which open the GUI on that tab through a `prism:navigate` window event.
  - Pause Background Jobs: the worker's job loops honour `WorkerState.jobs_paused`.
  - Rescan All Sources, Restart Worker and Open Worker Data Folder.
  - Start at Login and Quit.
- **Admin tab:** inside the desktop app it shows the same controls in a "This computer's worker" card.
- **Lifecycle:**
  - Closing the window hides it to the tray. On macOS the app is accessory-only (no Dock icon, no focus taken) while hidden; clicking the Dock icon reopens the window.
  - Quit, Cmd+Q, Ctrl+C and SIGTERM all exit through `RunEvent::Exit`, which stops the worker and its embedded PostgreSQL.
- **Verification:**
  - `pnpm devtop` (tray mode): the worker answers directly and through Vite, the macOS status item is present, and no app takes focus.
  - Ctrl+C exits 0 with PostgreSQL shut down cleanly, ports freed and no leftover processes.
  - The desktop smoke tests cover job counts, rescan and pause/resume. `cargo check --features tauri/custom-protocol` passes for the bundled build.

### Added between cycles: Capacitor dev loop (`pnpm devios` / `pnpm devandroid`)
- **What it runs:** the worker and Vite as in `pnpm dev`; Vite binds `127.0.0.1` so simulators and emulators can reach it. Then (`scripts/dev-mobile.mjs`):
  - `cap sync` with `PRISM_CAP_DEV_SERVER_URL`, so `capacitor.config.ts` sets `server.url` to the Vite dev server: the app loads the live web UI and edits hot-reload. Under an `http:` origin the web app talks to the worker through Vite's `/api` proxy.
  - **iOS:** builds for the Simulator (`apps/mobile/ios/DerivedData`). The simulator comes from `PRISM_IOS_SIMULATOR` (UDID or name), else a booted iPhone, else the first iPhone on the newest runtime. It boots the simulator, installs the app and launches it with its console streamed as `[ios]`.
  - **Android:** `gradlew :app:assembleDebug`. The device comes from `PRISM_ANDROID_SERIAL`, else the first one `adb` sees, else an emulator (`PRISM_ANDROID_AVD`, the first existing AVD, or a newly created `Prism_Dev` built from the newest installed system image). It then sets up `adb reverse` for the Vite port, installs and starts `.MainActivity`, and streams `Capacitor/Console` logcat as `[android]`.
- **Ctrl+C** stops the services as in `pnpm dev`, then undoes what the script did, newest first: it stops the app, shuts down a simulator or emulator only if the script booted it, removes the `adb reverse` port, and restores the bundled config with `cap copy`. Builds are killed by process group and Gradle runs without a daemon, so nothing is left behind.
- **iOS 27 needs the UIScene lifecycle.** Apps without it are terminated at launch (`_UIApplicationEvaluateRuntimeIssueForNoSceneLifecycleAdoption`). `Info.plist` now declares a scene manifest that loads `Main.storyboard`. `SceneDelegate` (in `AppDelegate.swift`) forwards URL opens and universal links to Capacitor's `ApplicationDelegateProxy`, including those delivered at cold launch.
- **Verification:**
  - On an iPhone 18 Pro (iOS 27.0) simulator and a `Prism_Dev` Android 36 emulator, the live-reload build opens First-Run Setup through the Vite proxy. A web edit appeared on the simulator without a rebuild.
  - Ctrl+C during the build exits 0, and a bad simulator or AVD exits 1. In every case the ports are freed, no processes are left and neither native config has a `server.url`.
  - `build:ios` and `build:android` still pass.

### Added between cycles: mode menu navigation
- The top-left menu switches between modes: Watch, Listen, Read, Import (main profile only) and Admin (admins only).
- Each mode has its own sections. Phones show them in a bottom tab bar; wider screens show them in the header. Picking a mode returns to the section you last used there; the choice is stored per device.
  - Watch: Home, Movies, Shows, Podcasts. Listen: Music, Audiobooks, Podcasts, Playlists, Queue, Stats. Read: Library, Progress. Import: Pending, Upload. Admin: Settings, Storage, Libraries, Users.
- `prism:navigate` from the desktop tray still accepts the old tab names (`pending` opens Import > Pending, `admin` opens Admin > Settings).
- Explanatory subtext is gone from page headers, cards and empty states. Library chips only appear when there is more than one library.
- Phones: form fields are 16px so iOS doesn't zoom into them. The app draws edge to edge (`viewport-fit=cover`, iOS `contentInset: "never"`), and the header, tab bar, mini player and overlays pad themselves with `env(safe-area-inset-*)`.
- The web E2E suites navigate through the mode menu. The kids-profile check opens the menu and confirms Admin and Import are missing from it.

### Added between cycles: identification refinements and the Import/Admin/Profiles/Auth split
- **Request:** testing with real files showed untagged music listed by raw file name under "Unknown Artist", PDFs titled by export ids, multi-file audiobooks that would not play, album tracks with no artist, and no online lookup for music or books. The Import, Admin, profile and sign-in screens were also still single large components.
- **Delivered:**
  - `phase2_ingest.rs` became the `ingest/` module (audio, audiobook, podcast, ebook, artwork, identify); `identifier.rs` and `fingerprinting.rs` became folders too. No behaviour change.
  - Music file names are parsed when tags are missing (`prism_media::audio_name`). PDF titles come from Info, XMP, the page-1 heading, then the outline; machine ids are never titles.
  - Playback sessions accept `audiobook_part` files, and the player carries on into the next part.
  - Album dialogs show a track's artist when it differs from the album artist.
  - MusicBrainz and Open Library are asked after ingest, paced at one request per 1.1 s per service with a generic User-Agent. Only confident matches apply; the rest become Pending suggestions. Setting `online_metadata_enabled`, on by default.
  - Re-identify a library (admin job with progress; never touches manual or locked items; never downloads) and a per-source "Download cloud files" switch (migration 0004, `sources.cloud_download_enabled`). Cloud downloads now wait for iCloud to finish before evicting, so they are really removed.
  - Pending shows the parsed guess and the top suggestion as a one-click accept; Identify is prefilled from the parsed title and artist or author.
  - Web: `features/import`, `features/admin`, `features/profiles` and `features/auth` replace the old components (no file over 150 lines). The sign-in screen uses the lazy `AmbientWaves` background.
  - The pipeline is described in [IDENTIFICATION.md](IDENTIFICATION.md).
- **Verification:**
  - Unit tests for the file-name parser, PDF titles and match confidence; worker tests `identification_test`, `online_match_test` (mock MusicBrainz and Open Library), `reidentify_test`, and opt-in `cloud_names_test` on iCloud Drive.
  - Phase 2 E2E plays a two-part audiobook into its second file. Phase 3 accepts an AcoustID suggestion from the Pending row.
  - Real media (local clones of 61 untagged MP3s and 1 PDF): 0 to 56 tracks with an artist and clean title; 19 matched on MusicBrainz at ingest (18 on a later re-identify, with 2 lookups lost to MusicBrainz 503s), 2 sent to Pending; the PDF went from its ULID to "QA4 Follow-up Garden Check-in session report". The iCloud folder's placeholder count was unchanged.

### Cycle 9: Phase 3 Part A acceptance suite & cleanup audit
- `tests/e2e/run_phase3_acceptance.sh` runs `run_phase2_acceptance.sh` (Phases 1 and 2, mobile and desktop builds), then every Phase 3 Rust, Vitest and Playwright check.
- It finishes with the disk-budget assertion and the full cleanup audit.

---

## 4. Deferred to Part B (after real-device testing)
- Phase 7 Cycle 269 connected the phone lock screen to Watch Together for the
  WebView player. Check real lock screens, interruptions and headset buttons
  on both phones. Standalone native video playback remains separate.
- Native (non-WebView) player sync on iOS/Android when playing through the loopback decryptor with AVPlayer/ExoPlayer.
- Real-device validation of Watch Party drift on mobile networks, background audio with normalization gain, and offline annotations sync.
- Phase 7 Cycle 267 added opt-in PIN storage in iOS Keychain and Android Keystore.
  Test the prompt, changed enrollment, lockout, forgetting and password fallback on both phones.

---

## 5. Part A Completion Checklist
- [x] **Cycle 1:** PHASE_3.md, migration 0003, Phase 3 repos, protocol DTOs + Watch Party WS messages, OpenAPI/TS regenerated; embedded + Docker PG16 parity.
- [x] **Cycle 2:** Watch Together engine + property tests + 3-member WS latency integration tests.
- [x] **Cycle 3:** Web sync controller + Watch Party UI + multi-context Playwright (< 300 ms, barrier gating, encrypted S3).
- [x] **Cycle 4:** Playlists / smart / collaborative, history & stats, R128 + normalization, Listen UI + E2E.
- [x] **Cycle 5:** Annotations + Markdown export, bookshelves, goals, series progress, cross-context E2E.
- [x] **Cycle 6:** Intro/credits detection (±1 s) + skip buttons + auto-skip.
- [x] **Cycle 7:** Collections + TMDB grouping, version switcher, kids profiles with server-side enforcement.
- [x] **Cycle 8:** Opt-in AcoustID + keyframe hashing → Identify suggestions.
- [x] **Cycle 9:** `run_phase3_acceptance.sh` green, disk < 25 GB, zero leaks, clean git status.
