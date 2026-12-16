# Prism — Phase 6 Implementation Guide & Checklist

> **Scope:** identification, sync and UI polish on hardware we already have: an identification benchmark with numbers, a private and self-healing event socket, progress and preferences per profile with newest-wins conflict handling, video name parsing v2, S3 video probing, extras and missing episodes, audiobook, podcast and lyrics metadata, a metadata editor, resume on launch (issue #1), presigned-link renewal, one scrub bar for every player, and the fixes from a fresh UI audit.
> **Not in scope:** Part B hardware testing ([PHASE_4.md §4](./PHASE_4.md#4-deferred-to-part-b-after-hardware-testing), [PHASE_5.md §4](./PHASE_5.md#4-deferred-to-part-b-after-hardware-testing)), store submissions, entitlements and app IDs. A Spotify Connect-style remote control (see and steer playback on other devices) is deferred; Cycle 7 builds resume on launch only.
> **Parent Blueprint:** [`docs/PLAN.md`](./PLAN.md) | **Prior Phases:** [`PHASE_1.md`](./PHASE_1.md) … [`PHASE_5.md`](./PHASE_5.md)

---

## 1. Core Architectural Invariants (carried over and extended)

1. **Everything in [`PHASE_5.md` §1](./PHASE_5.md#1-core-architectural-invariants-carried-over) still holds.**
2. **Identification changes come with numbers.** The Cycle 0 benchmark scores every identification change: correct, wrongly auto-applied, left in Pending. A change that raises the wrongly-applied count does not land. Before and after numbers go into the cycle's notes, the same way performance numbers did in Phase 5.
3. **An event goes only to someone allowed to see it.** The worker filters every `ServerEvent` by user, profile and library access before it leaves the socket. Kids limits apply to events exactly as they do to lists.
4. **Per-person state belongs to the profile.** Progress, ratings and per-item preferences are keyed by profile (the account's main profile is a profile too). Admin and account settings stay on the user.
5. **Newer wins, measured on the device.** A progress write carries the time it was made on the device. The worker keeps it only when it is newer than what it holds, so a phone or car that syncs late cannot rewind a newer position.
6. **Keyless providers first, and polite.** New catalogs (Audnexus, iTunes podcast search, LRCLIB) go through `prism_media::polite`, get mock servers via `PRISM_*_API_BASE_URL` in tests, and use the generic User-Agent from [`IDENTIFICATION.md`](./IDENTIFICATION.md#provider-etiquette).

---

## 2. Data Model

One migration per cycle that needs one. Migrations 0001–0012 are never edited.

| Migration | Area | Tables / columns |
|---|---|---|
| `0013_profile_state.sql` | Per-profile state | `profile_id` on `playback_progress`, `user_item_ratings` and `user_item_prefs`, with new primary keys; `playback_progress.client_updated_at` |
| (planned) | Video identification | Multi-episode files (one file, several episode items), extras linked to their parent item, stacked movie parts |
| (planned) | Book and audio metadata | Narrator, series and ASIN on audiobooks; provider IDs for podcasts; fetched lyrics |
| (planned) | Resume on launch | Per-profile, per-device last UI state (mode, tab, page, what was open and where) |

Cycles fill in the real migration names as they land.

---

## 3. Execution Cycles

### Cycle 0: Audit and benchmark
**Findings so far** (from reading the code while planning this phase):

*Sync*
- `GET /api/v1/ws` (`routes/ws.rs`) forwards every `ServerEvent` to every signed-in client. `ProgressSynced` carries another user's item and position; `SourceFileDiscovered` carries file names and paths from libraries the viewer may not have access to.
- `playback_progress`, `user_item_ratings` and `user_item_prefs` are keyed by `(user_id, item_id)`. Every profile on an account shares Continue Watching, resume points, ratings and audiobook speed. `play_history` and `annotations` already carry `profile_id`.
- `upsert_progress` stamps `NOW()` and overwrites, so the last write to reach the worker wins even when it was made earlier.
- `PrismClient.connectEvents` never reconnects after the socket drops. The web app handles four event types; `annotations_changed`, `playlist_changed` and `markers_updated` are never used. Any user's progress heartbeat (every 10 s) invalidates every client's media homes.
- `PlaybackSessionResponse.expires_at` is sent, but nothing renews a presigned URL before it expires. PLAN.md §12 promises `POST /playback/session/{id}/renew`; it doesn't exist.

*Identification*
- `tv_sxe_regex` matches `S01E01-E02` but doesn't capture the second episode, which is lost.
- Not parsed: anime names (`[Group] Show - 12 [1080p][ABCD1234].mkv`, absolute numbering), date-based episodes (`Show.2024.03.15`), bare `03 - Title.mkv` inside a `Season 1/` folder, multi-part movies (`cd1`, `part2`), `imdbid` / `tvdb` tags, and a movie folder's name when the file name is junk.
- Video on S3 is still not probed at identification ([PHASE_5.md Cycle 0](./PHASE_5.md#cycle-0-audit-and-plan)), so length-based rules can't run on it.
- Extras (`Featurettes/`, `-trailer`) are kept out of the catalog and end up in Pending rather than on their movie or show.
- Audiobooks get no online metadata (no narrator, series or chapters); podcasts get none at all. Lyrics come only from `.lrc` sidecars and embedded tags.
- There is no metadata editor: an item can be re-matched (`POST /items/{id}/identify`) but its fields and artwork can't be edited or locked by hand.

*UI* (open issue #1)
- Audio can't be scrubbed: `MiniBar`'s seek line is a `<button>` that seeks on click only, with no drag or touch scrubbing.
- Only the music queue survives a relaunch (`audioStore` resume). The mode, tab, open page, video and book do not.

**Build:**
- `tests/fixtures/identification/`: 300–500 realistic paths across all six types, each with its expected result (kind, title, year, show/season/episode, artist/album, author, or "Pending"). Include scene releases, anime, multi-episode, date-based, season-folder bare numbers, extras, multi-part movies, compilations and Various Artists, multi-disc albums, audiobook folders and single M4Bs, podcast episodes and machine-named PDFs.
- A scorer (worker integration test, ignored by default like `perf_probe_test.rs`) that runs the parsers and the identifier against the fixtures with every provider mocked, and prints correct / wrongly applied / Pending per type.
- `scripts/ui-shots.py` at all four widths in both schemes; list the defects found.

**Verify:** the scorer runs and prints a baseline table, recorded here. Screenshots taken with no page errors; defect list recorded here.

### Cycle 1: Event socket
**Build:**
- Per-connection filtering in `routes/ws.rs`: user- and profile-scoped events (`ProgressSynced`, `AnnotationsChanged`) go only to that user's sessions on that profile; library events (`SourceFileDiscovered`, `ItemProcessingUpdated`, `ItemIdentified`, `ScanProgress`, `MarkersUpdated`) only to users with access to the library, with kids limits applied; admin events (`JobsChanged`, `UploadProgress`, `RelayStatus`, `TranscodeStatus`) only to admins on their main profile; `PlaylistChanged` only to the owner and collaborators.
- Client: reconnect with backoff and a fresh access token; resubscribe after a token refresh or profile switch.
- Web: targeted cache updates (patch the item's progress instead of invalidating every home), and handlers for annotations, playlists and markers so other devices' changes show live.

**Verify:** worker test with two users and a kids profile: each socket receives only its events. Vitest for the reconnect. Web E2E: progress made in one browser updates Continue Watching in a second browser for the same profile only.

### Cycle 2: Per-profile state and conflict handling
**Build:**
- `0013_profile_state.sql`: progress, ratings and item prefs keyed by profile. Existing rows move to the account's main profile.
- `UpdateProgressRequest.client_updated_at`; the upsert keeps a write only when it is newer. Responses tell the client when its write was stale so it can adopt the newer position.
- Offline progress queue on the phone and car paths (web vault, native car players): writes made offline are kept with their device time and replayed on reconnect.

**Verify:** worker tests: a kids profile's progress never reaches the main profile's Continue Watching, ratings and speed are per profile, an older write after a newer one is ignored, and a migrated database keeps every existing row. Swift and Android JVM tests for the queued replay.

### Cycle 3: Video name parsing v2
**Build:** in `prism_media::parser`: multi-episode files (one file, every episode it covers), anime release names with absolute numbering, date-based episodes, bare episode numbers inside season folders, specials (`S00`, `Specials/`), multi-part movie stacking, `imdbid` / `tvdb` tags, folder-name fallback for movies, and sequel numeral normalization (`II` / `2`).

**Verify:** parser unit tests for each pattern, then the benchmark: video scores before and after, with no rise in wrongly applied.

### Cycle 4: Video probing, extras and missing episodes
**Build:**
- Probe video on S3 at identification from a ranged, temp copy (decrypted when needed, deleted afterwards), the same way Phase 5 Cycle 2 did for audio and books.
- Extras attach to their movie or show and show up on its page; they leave Pending.
- TMDB and TVmaze ties are broken on runtime and year.
- Missing episodes per season from the provider's episode list, shown on the season page.

**Verify:** `s3_ingest_test.rs` extended (MinIO) for probed S3 video; worker tests for extras and missing episodes; benchmark numbers.

### Cycle 5: Audiobook, podcast and lyrics metadata
**Build:**
- Audiobooks: Audnexus lookup (narrator, series and position, chapters, cover) with Open Library as the fallback, under the existing confidence rules.
- Podcasts: iTunes podcast search for the show's name and artwork.
- Lyrics: synced lyrics from LRCLIB (no key) for tracks without `.lrc` or embedded lyrics, used by the existing `LyricsPanel`.

**Verify:** `prism-media` provider tests against mock servers; worker tests for confident, suggested and no-match results; benchmark numbers for audiobooks and podcasts.

### Cycle 6: Review tools
**Build:**
- Metadata editor on every detail page: edit title, year, overview and the kind's fields; choose artwork from provider candidates or upload one; lock the item (`metadata_locked`).
- "Fix match" from every detail page, not just Pending.
- Pending bulk actions: accept every confident suggestion, group rows by show or album, identify a group at once.

**Verify:** worker tests for edits, locks surviving Rescan all, and bulk apply; web E2E for the editor and bulk actions; screenshots.

### Cycle 7: Resume on launch and link renewal
**Build:**
- Issue #1: on launch the app returns to the mode, tab and page it was on, with whatever was playing or open (audio, video, book) loaded and paused 5 s before where it stopped. Kept per profile and device, both locally and on the worker, so a fresh install or a cleared browser restores it too.
- `POST /api/v1/playback/session/{id}/renew`: clients renew a presigned S3 URL before `expires_at` and keep playing without a restart. A long pause past expiry renews on resume.

**Verify:** web E2E: play a video, a track and a book, reload, and each comes back paused 5 s earlier on the same mode, tab and page. Worker test for renew (expired, revoked and kids-blocked sessions refused). Player test with a short-lived URL that renews mid-playback.

### Cycle 8: One scrub bar
**Build:** a shared scrub component for the audio mini bar, Now Playing, the HTML5 video player and `MpvStage`: drag and touch scrubbing with a time preview (trickplay frames on video), chapter ticks, keyboard seeking and a larger touch target on phones.

**Verify:** Vitest for the component's pointer and keyboard math; web E2E: drag-scrub audio in the mini bar and Now Playing, touch-scrub at phone width, video still shows trickplay frames; screenshots.

### Cycle 9: UI audit fixes and first-run setup
**Build:**
- The defects from Cycle 0's screenshots.
- Detail pages: Extras and Missing sections (from Cycle 4), and the editor entry point (from Cycle 6).
- First-run setup after bootstrap: add a library and a storage location, set a TMDB key (optional, with what it adds), watch the first scan's progress.

**Verify:** web E2E for first-run setup on an empty worker; screenshots at all four widths in both schemes.

### Cycle 10: Acceptance, docs and screenshots
**Build:**
- `tests/e2e/run_phase6_acceptance.sh`, chaining `run_phase5_acceptance.sh`, then Phase 6's worker suites, the benchmark, `tests/e2e/run_phase6_web_e2e.py` and the disk and cleanup audit.
- Docs: this file, `PLAN.md`, `IDENTIFICATION.md`, `UI.md`, `SERVER_ADMIN.md`.

**Verify:** the full un-skipped `bash tests/e2e/run_phase6_acceptance.sh` passes end to end; the benchmark's final table compared with Cycle 0's.

---

## 4. Deferred
- Everything already on Part B ([PHASE_4.md §4](./PHASE_4.md#4-deferred-to-part-b-after-hardware-testing), [PHASE_5.md §4](./PHASE_5.md#4-deferred-to-part-b-after-hardware-testing)).
- Remote control across devices (see what plays elsewhere, steer it, move playback here). Cycle 7's server-side resume state is the groundwork.

---

## 5. Completion Checklist
- [ ] **Cycle 0:** identification benchmark with a baseline, UI screenshot audit.
- [ ] **Cycle 1:** filtered, reconnecting event socket with live updates.
- [ ] **Cycle 2:** per-profile progress, ratings and prefs; newest-wins progress; offline replay.
- [ ] **Cycle 3:** video name parsing v2.
- [ ] **Cycle 4:** S3 video probing, extras, missing episodes.
- [ ] **Cycle 5:** audiobook, podcast and lyrics metadata.
- [ ] **Cycle 6:** metadata editor, Fix match, Pending bulk actions.
- [ ] **Cycle 7:** resume on launch; presigned-link renewal.
- [ ] **Cycle 8:** one scrub bar for every player.
- [ ] **Cycle 9:** UI audit fixes and first-run setup.
- [ ] **Cycle 10:** `run_phase6_acceptance.sh` green, docs and screenshots.
