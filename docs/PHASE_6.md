# Prism — Phase 6 Implementation Guide & Checklist

> **Scope:** identification, sync and UI polish on hardware we already have: an identification benchmark with numbers, a private and self-healing event socket, progress and preferences per profile with newest-wins conflict handling, video name parsing v2, S3 video probing, extras and missing episodes, audiobook, podcast and lyrics metadata, a metadata editor, resume on launch (issue #1), presigned-link renewal, one scrub bar for every player, and the fixes from a fresh UI audit.
> **Not in scope:** Part B hardware testing ([PHASE_4.md §4](./PHASE_4.md#4-deferred-to-part-b-after-hardware-testing), [PHASE_5.md §4](./PHASE_5.md#4-deferred-to-part-b-after-hardware-testing)), store submissions, entitlements and app IDs. Cycle 7 builds resume on launch only. Seeing and steering playback on other devices came in [Phase 7](./PHASE_7.md), Cycles 112, 115 and 116.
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
| `0013_profile_state.sql` | Per-profile state | `profile_id` (NULL = main profile) and a generated `profile_key` on `playback_progress`, `user_item_ratings` and `user_item_prefs`, primary keys `(profile_key, item_id)`; `playback_progress.client_updated_at` |
| `0014_provider_season_episodes.sql` | Video identification | `provider_season_episodes` (each provider season's episode list, refreshed weekly) for missing episodes. Multi-episode files (Cycle 3) and extras (`item_kind = 'extra'` with `parent_id`) needed no schema |
| `0015_listen_metadata.sql` | Audiobook, podcast and lyrics metadata | `provider_lookups` (cached directory answers, such as a podcast's show); `music_track_details.lyrics_source` (`file` or `lrclib`) and `lyrics_checked_at`. Narrator, series and ASIN already had columns |
| `0016_launch_state.sql` | Resume on launch | `launch_states` (`profile_key`, `device_id`, `platform`, the client's `state` JSON, `client_updated_at`): each profile's last app state per device |


---

## 3. Execution Cycles

### Cycle 0: Audit and benchmark
**Findings from planning** (from reading the code):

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

**Delivered:**
- `tests/fixtures/identification/corpus.txt`: 364 files with the result each should get: 84 movies, 78 episodes, 54 tracks, 25 ebooks, 23 audiobooks, 16 podcast episodes, 7 comics, 14 extras, 3 subtitles, 36 that need a person (Pending) and 24 that aren't media. It covers clean Plex/Jellyfin layouts, scene and web releases, anime with release groups and absolute numbers, multi-episode files, date-based shows, bare numbers in season folders, specials, same-name shows and remakes, multi-part and multi-version movies, extras and samples, tagged, placeholder-tagged and untagged music, multi-disc albums, compilations, audiobook folders and single M4Bs, podcast episodes, EPUBs, machine-named PDFs, comics and sidecar junk. `catalog.json` is what the mocked providers know, with decoys.
- `crates/prism-worker-lib/tests/identification_bench_test.rs` (ignored by default): writes every fixture as a real file (H.264 videos of the right length at a few KB each, silent tagged MP3/M4A/M4B/FLAC/OGG/WAV, EPUBs with OPF metadata, PDFs, CBZs with ComicInfo), serves TMDB, TVmaze, Deezer, iTunes, MusicBrainz, Open Library, Audnexus and LRCLIB from one local mock, scans the folder with a real worker and grades each file: **correct**, **incomplete** (the right thing missing a field, a multi-episode file covering only some of its episodes, or parts of one item split up), **pending**, **wrong** (filed as something it isn't, or junk filed at all) or **missing**. It runs with a TMDB key and keyless, prints a table per kind and every non-correct file with what it got, and fails when any kind has more wrong answers than `baseline.json`. `PRISM_BENCH_REPORT` writes the same as Markdown; [`tests/fixtures/identification/README.md`](../tests/fixtures/identification/README.md) explains the rest. A full run takes about 30 s.
- `prism_media::polite::set_gap_override` lets the benchmark skip the providers' courtesy gaps when every provider is a local mock. `Harness::start_with` takes a full `WorkerRuntimeConfig`.
- UI audit: `scripts/ui-shots.py` at phone, tablet, desktop and wide (390, 820, 1280 and 1920 px) in light and dark.

**Baseline** (TMDB key / keyless where they differ):

| Kind | Files | Correct | Incomplete | Pending | Wrong |
|---|---:|---:|---:|---:|---:|
| audiobook | 23 | 5 | 8 | 0 | 10 |
| comic | 7 | 4 | 0 | 0 | 3 |
| ebook | 25 | 11 | 1 | 2 | 11 |
| episode | 78 | 34 | 5 | 39 | 0 |
| extra | 14 | 0 | 0 | 14 | 0 |
| ignore | 24 | 9 | 0 | 15 | 0 |
| movie | 84 | 65 / 63 | 0 / 4 | 19 / 5 | 0 / 12 |
| pending | 36 | 27 / 24 | 0 | 0 | 9 / 12 |
| podcast | 16 | 8 | 0 | 0 | 8 |
| subtitle | 3 | 3 | 0 | 0 | 0 |
| track | 54 | 41 | 3 | 2 | 8 |
| **All** | **364** | **207 / 202** | **17 / 21** | **91 / 77** | **49 / 64** |

**Benchmark findings** (wrong and pending answers by cause):
- Titles copied from file names with the noise left in. Audiobooks: "Mistborn 1 - The Final Empire", "Educated by Tara Westover", "Stephen King - The Shining (Narrated by Campbell Scott)". Ebooks: "Cal Newport - Deep Work", "Herbert, Frank - Children of Dune", "OceanofPDF.com The Midnight Library - Matt Haig". Podcast episodes: "Huberman Lab - Sleep Toolkit", "#400 – Elon Musk". Comics: "Batman 050 (2018) (Digital) (Zone-Empire)" rather than "Batman #50". 8 audiobooks get no author even when the folder or file name has one.
- Junk filed as media instead of Pending: `Track 07.mp3`, `Voice 001.m4a`, `New Recording 3.m4a`, `audio_2023-05-01_12-30-45.mp3` become tracks by "Unknown Artist"; `book.epub`, `ebook (1).epub` and `Scan 2023-04-01 10.22.31.pdf` become ebooks.
- Music: a disc folder is read as the album and the album as the artist (`Pink Floyd/The Wall/CD1/01 In the Flesh.mp3` → "The Wall" / "CD1"). Placeholder tags win over a good path (`Massive Attack/Mezzanine/04 Inertia Creeps.mp3` tagged "Unknown Artist" / "Track 4"). `1-01 Come Together` keeps its disc-track prefix; "(Official Video)" and "- Remaster" stay in titles and become the album.
- Podcasts: a `Season 1/` folder becomes the show ("Season 1" instead of "Serial").
- Keyless mode files any parsed name as a movie: "VIDEO TS", "Title T00", "Fc", "Group] Akira", and junk videos too (24 wrong against 9 with a key).
- Video left in Pending with a TMDB key (39 of 78 episodes, 19 of 84 movies): `S00` specials; anime release groups and absolute numbers (`[SubsPlease] Jujutsu Kaisen - 30`); date-based shows (`The.Daily.Show.2024.03.14`); bare numbers in season folders (`Season 02/05 - Breakage.mkv`, `Episode 6.mkv`); `101`, `[4.13]`, `Season 4 Episode 14` and `S4.E15`; abbreviations (`GoT`, `TNG`); `(UK)` / `US` country tags; names with numbers (`1917`, `2012`, `Blade.Runner.2049.2017`, `2001.A.Space.Odyssey.1968`); junk file names in a well-named folder (`movie.mkv`, `VIDEO_TS.mkv`, `title_t00.mkv`); sequel numerals (`Rocky.2` for "Rocky II", `Part 3`). File names without the apostrophe or accent ("Pans Labyrinth", "Oceans Eleven", "Greys Anatomy", "Amelie", "Shogun") fail the confidence check: `normalize_title` splits "Pan's" into "pan s" and drops non-ASCII letters. An `.nfo` without a TMDB id stops the TMDB search entirely (Gladiator).
- Multi-episode files are filed as their first episode only (5).
- All 14 extras and 15 of the 24 non-media files sit in Pending: samples, `.DS_Store`, `Thumbs.db`, `desktop.ini`, `.part`, `.!qB`, `.cue`, `.log`, `.m3u`, `metadata.db`, `readme.txt`, `archive.zip`.
- Nothing fetches synced lyrics (3 incomplete tracks) or audiobook narrators and series (Audnexus is never asked).

**UI defects** (from the screenshots):
- Phone Now Playing has no seek bar at all (issue #1). The page behind it shows its own cover beside Now Playing's, and the mini bar stays on screen under the expanded player, cutting off the Lyrics heading.
- Movies on phone and tablet: the filters wrap into three ragged rows beside "All movies", and the sort-direction button sits alone on its own line.
- Watch → Home and Podcasts: podcast episode cards show the raw kind `podcast_episode` as their subtitle instead of the show.
- Settings → Watch is an empty page ("No Watch settings yet") with its own tab at every width.
- Detail pages at 1920 px: with no backdrop, the 300×450 poster is stretched across the hero and its edges come out jagged.
- Watch's red accent makes the focused, empty invite field in Join a watch party and its disabled Join button look like an error.
- Phone EPUB contents: no scrim, and the page text shows cut off at the drawer's edge.
- Non-media files in Pending (above) also inflate the "N pending" chip on every home page.

**Found in Cycle 0:** the worker's embedded PostgreSQL wouldn't start when the worker inherits an empty locale (`LANG=""`, as from a bare shell or a launchd agent): macOS postgres stops with "postmaster became multithreaded during startup". The cluster is created with `--locale=C`, so the worker now starts it with `LC_ALL=C`. Separately, a release build of `sqlx-macros` on this Mac produces a library dyld refuses ("mis-aligned LINKEDIT string pool"), so the benchmark runs on the debug profile.

**Verification:** the benchmark ran twice with identical counts (no failed jobs when scored; only the periodic collection and rescan jobs were waiting). `cargo clippy -p prism-worker-lib -p prism-media -p prism-db --tests -- -D warnings` is clean. The UI audit took 248 screenshots per scheme with no page errors.

### Cycle 1: Event socket
**Delivered:**
- Every event now goes through one router task (`crates/prism-worker-lib/src/events.rs`), which works out its audience once:
  - Progress and annotations go to the user's sessions on the profile that made the change.
  - Scan and file events go to users who can read one of the source's libraries.
  - Identified, processing and marker events go to readers of the item's library, with the item's rating attached.
  - Playlist changes go to the owner and collaborators, or to everyone when the playlist is public.
  - Jobs, uploads, transcodes and relay status go to admins on their main profile. An upload also reaches its uploader.
  - Library lookups are cached for 10 s. A deleted playlist's audience is read before the delete.
- `routes/ws.rs` signs the socket in with the session token. Each socket keeps a viewer (user, session, profile, admin role, content limits, readable libraries) and forwards only the events that viewer may see:
  - A limited profile gets item events only for items its rating rules allow, and never file names.
  - The viewer refreshes every 5 s, so a profile switch, a permission change or a new library takes effect without reconnecting. Admins see every library at once.
  - When the session ends (logout or revocation), the socket closes with code `4401`.
- Client (`@prism/api-client` `connectEvents`):
  - Reconnects with jittered exponential backoff (1 s, doubling to 30 s).
  - Reads the token fresh on every attempt. It refreshes the session first when the token is expired or about to be, or when the worker closed with `4401`.
  - `onOpen` tells the caller whether this was a reconnect.
- Web (`apps/web/src/lib/serverEvents.ts`):
  - Progress is patched into every cached query that holds the item, keeping unchanged parts as they are. Only that item's tab home refetches, and only when the item joins or leaves a progress shelf.
  - Identified, scan and pending events refetch the homes or the Pending list, at most once a second during a burst.
  - Playlist changes refetch the playlists and that playlist. Marker changes update the item and the open player's markers.
  - Annotation changes reload the open reader's annotations. The fallback poll there went from 3 s to 30 s.
  - After a reconnect the homes and playlists refetch and open readers reload.
  - The socket reopens on a profile switch.
- Found in this cycle: the web app asked for `/api/v1/me/restrictions` on the sign-in screen and got a `401`, and the failed answer could linger after sign-in. It's now asked only once signed in.

**Verification:**
- `events_test.rs` opens three sockets: an admin on the main profile, the same admin on a kids profile (up to PG, nothing unrated), and Bob, who can read only the shared library. It checks:
  - Scan events for each library reach only the users who can read it, and never the kids profile.
  - An R-rated item's identified and marker events skip the kids profile; a G-rated one reaches it.
  - Progress and bookmarks reach only the profile that made them.
  - `jobs_changed` reaches only the admin on the main profile.
  - Private playlists reach their owner, then a collaborator once added, and the delete reaches both. Public playlists reach everyone.
  - Switching the kids session back to the main profile takes effect within the 5 s refresh.
  - Logging out closes the socket with `4401`.
- Unit test `events::tests::routes` (which viewer sees which route). `activity_test.rs` updated for routed events.
- Vitest:
  - `events.test.ts`, 6 tests: events delivered and a reconnect after a drop with the current token; backoff that grows, caps and resets once connected; a fresh token after a `4401` close; an expired token refreshed before connecting; disconnect stopping for good; reading `exp`.
  - `serverEvents.test.ts`, 6 tests: progress patched wherever the item is cached with everything else kept as it was; only the item's home refetched when it starts or finishes; every home refetched for an item not cached; a scan's burst coalesced into one Pending refresh; a changed playlist refreshed; subscribers getting every event until they leave.
- `run_phase6_web_e2e.py` `live_sync`: three browsers sign in as the admin, two on the main profile and one on the kids profile.
  - Progress written from the first appears on the second's Continue watching without a reload (0.1 s locally).
  - The kids profile's page still has no Continue watching row 3 s later.
  - Marking the episode finished from the first takes it off the second's shelf.
- Screenshots: the second browser's Continue watching after the live update (desktop and phone, light and dark).
- Clippy (`-D warnings --tests`) on `prism-worker-lib` and `prism-worker`; the full `prism-worker-lib` suite; `pnpm typecheck`; `pnpm test`.

### Cycle 2: Per-profile state and conflict handling
**Delivered:**
- `0013_profile_state.sql`:
  - `playback_progress`, `user_item_ratings` and `user_item_prefs` each get a `profile_id` (NULL is the main profile, as on sessions; deleting a profile deletes its state).
  - Each also gets a generated `profile_key`: the profile's id, or the user's for the main profile. Postgres 14 has no `NULLS NOT DISTINCT`, so the key column stands in.
  - The primary keys are now `(profile_key, item_id)`.
  - Existing rows have no profile, so they stay on the main profile, where they were shown before.
  - `playback_progress.client_updated_at` was added, and existing rows take their `updated_at`.
- Worker:
  - Requests act as the session's profile (`AuthUser::scope`, `ProfileScope` in `prism-db`). Every home shelf, detail, browse, car, offline-rule, history, series and smart-playlist query reads that profile's progress and ratings.
  - Smart playlists rate by the profile; play counts stay account-wide.
  - Offline rules follow the device's profile.
  - The admin's now-playing view shows whichever profile played last.
- Newest wins: `UpdateProgressRequest.client_updated_at` is the time the write was made on the device. Omitted means now, and a time ahead of the worker's clock counts as now, so a fast clock can't block later writes.
  - The upsert keeps a write only when that time is at least the held one.
  - Otherwise the response has `stale: true` and carries the newer position. No history, heartbeat or event follows, because nothing was played just then.
  - `ProgressDto` now carries `client_updated_at`.
- Offline queue, with the same rules everywhere:
  - Each write is stamped with the device's time.
  - Writes that can't get through (no answer, 401, 408, 429, 5xx) are kept, newest per item. Refusals (403, 404) are dropped.
  - Kept writes are replayed oldest first, only for the profile that made them, so switching profile while offline never misfiles them.
- Where the queue runs:
  - Web and the phone app's web layer, which covers vault playback: `ProgressQueue` in `@prism/player`, with every player and reader writing through `apps/web/src/lib/progressSync.ts`.
    - The queue lives in `localStorage`, filed under server, user and the last profile the worker reported (remembered for offline cold starts).
    - It's replayed on start, on the `online` event and on socket reconnect.
    - A stale answer patches the caches with the worker's position.
  - CarPlay: `ProgressQueue` in `PrismNativeCore`, a JSON file in Application Support.
  - Android Auto: `ProgressQueue.kt`, a JSON file in the app's files.
  - Both car players file writes under the car link's `baseUrl|userId|profile`, send the backlog ahead of the next report, and replay when CarPlay connects or the car service starts.

**Verification:**
- `profile_state_test.rs`, with an admin session on the main profile and another on a kids profile:
  - Each Continue Watching lists only its own progress, and the kids profile never sees the main profile's position on an item.
  - Ratings and speed / skip silence are per profile.
  - A write from 10 minutes earlier, sent after a newer one, comes back `stale` with the newer position, which stays.
  - A write without a time is applied. A clock a day ahead is clamped and doesn't block the next write.
  - Deleting the profile deletes its rows.
- `profile_state_migration_test.rs`: migrations 0001–0012 run on an empty database, rows are seeded, then 0013 runs with the rest. Both progress rows (play counts, completion and the backfilled device time), the rating and the preference survive on the main profile, and the kids profile starts empty.
- `db_integration.rs` and the smart playlist unit tests were updated for the profile-scoped API.
- `offline_test.rs`: a kids tablet's "next episodes" rule now ignores the parent's progress (its plan is empty until the kids profile starts the shows), then keeps Dark Show restricted as before.
- Vitest:
  - `progressQueue.test.ts`, 9 tests: device time, the oldest-first replay surviving a restart, stopping while unreachable, dropping refusals, stale answers, replaying only the owner's writes, a newer success clearing the queue, one flush at a time, which errors retry.
  - `progressSync.test.ts`, 3 tests: the owner (server, user, remembered profile), replay only for that profile, stale answers patched into the caches.
- Swift `ProgressQueueTests` (5): no-signal reports kept and replayed oldest first with their times, replay only for the linked profile, 503 kept and 404 dropped, the file store surviving a restart, which errors retry. The iOS Simulator build compiles the plugin with the queue.
- Android JVM, 5 new `CarPlaybackTest` cases (12 in all): the same five checks against a real HTTP server whose connections drop without an answer. `assembleDebug` builds.
- `run_phase6_web_e2e.py`:
  - `offline_replay`: the video player's write lands while online. With the browser context offline, the next write waits in `localStorage` with its time while the worker still holds the old position. Back online, it reaches the worker without a reload, keeping the time it was made, and the queue empties.
  - `live_sync` still passes on per-profile state.
- Clippy (`-D warnings --tests`) on `prism-db`, `prism-protocol`, `prism-worker-lib` and `prism-worker`; the full `prism-db` and `prism-worker-lib` suites; `pnpm typecheck`; `pnpm test`.

### Cycle 3: Video name parsing v2
**Delivered:**
- `prism_media::parser` reads far more of a video's name and folders:
  - **Multi-episode files.** `S01E01-E02`, `S02E12E13`, `S05E01-02`, `1x01-1x02` and ranges (`S01E01-E03` is three episodes) fill `episode_numbers`. Release details after an episode (`-720p`, `.eps1.0_…`) are not read as more episodes.
  - **Anime release names.** A leading release group (`[SubsPlease] `) or download site (`www.site.com - `) is removed, and so are bracketed checksums and release details (`[ABCD1234]`, `(1080p)`, `[BD 1080p]`, `(1280x720_Blu-ray_FLAC)`). `Show - 12`, `Show_19_`, `Show Episode 100`, `Show Session 06` and `Show S2 - 03` are episodes. A number with no season is an absolute episode (`absolute_episode`); inside a season folder it belongs to that season.
  - **Daily shows.** `Show.2024.03.14`, `Show - 2024-03-18 - Guest` and `Show 2023-02-01` give an `air_date` (checked as a real calendar date). The date is never taken as the show's first-air year.
  - **Bare numbers in season folders.** `05 - Breakage`, `E07 - …`, `Episode 6`, `101` and `102` (when the first digit is the folder's season), `[4.13]`, `Season 4 Episode 14`, `S4.E15` and `S01 E01`. `Part 2` and `Part One` in a TV folder are season 1 episodes (miniseries).
  - **Specials.** `S00E01` in `Specials/` or `Season 00/` is a season 0 episode, not an extra. An untagged clip there is still an extra.
  - **The show's folder.** The nearest folder that isn't a season, specials or extras folder, or a grouping such as `TV`, `Downloads` or `Anime`, names the show. Inside `Show/Season N/` the folder leads and the file's own name is the fallback, so `GoT.S08E04` is Game of Thrones and `Star.Trek.TNG` is The Next Generation. Elsewhere the file's name leads and the folder comes next.
  - **Movies.** The year is the last one after a title: `Blade.Runner.2049.2017`, `2001.A.Space.Odyssey.1968`, `1917.2019`, `2012 (2009)`. `Matrix Reloaded, The` reads as "The Matrix Reloaded". Stacked parts (`- cd1`, `- pt2`, `.Part1` after the year) fill `part_number`; `Part 3` before the year stays in the title. A `Title (Year)` folder names the film (Jellyfin's rule) and the file's name is the fallback. A file name that says nothing (`movie`, `VIDEO_TS`, `title_t00`, `fc-1080p`) uses the folder alone. `[imdbid-tt…]`, `{imdb-tt…}` and `[tvdbid-…]` tags are read like `{tmdb-…}`.
  - **Extras and recordings.** `NCOP`, `NCED`, creditless openings and endings, and a `-commentary` suffix are extras. Files in personal folders (`Home Videos`, `Camera Roll`, `DCIM`, `Screen Recordings`) and recordings such as `Zoom Meeting 2021-03-04` stay in Pending.
  - **Comparing titles.** `normalize_title` folds accents, drops apostrophes and reads `&` as `and`; `comparable_title` also reads sequel numerals alike (`II` = `2`; single letters such as `V` and `X` are left alone). "Pans Labyrinth", "Greys Anatomy", "Amelie", "Shogun" and "Rocky 2" now match. `ParsedVideoName::title_queries` lists the names worth searching: the file's or folder's name, then the other one, then their other numeral spellings.
- Worker identification (`identifier/video.rs`, `identifier/sources.rs`):
  - **Searching.** Each title query is searched in turn (at most four) until one gives a confident match. When none does, the top results' other names (TMDB `/alternative_titles`, TVmaze `/akas`) are compared with the queries: `Sousou no Frieren` finds "Frieren: Beyond Journey's End". A film needs a year for that.
  - **Ids.** IMDb and TVDB ids go through TMDB `/find`, or TVmaze `/lookup/shows` without a key.
  - **NFO files.** An `.nfo` without a TMDB id now names the search, which it used to stop: Gladiator was in Pending.
  - **Episodes.** Absolute numbers are counted through the show's regular seasons (TMDB `/tv/{id}` seasons, TVmaze `/shows/{id}/episodes`). Air dates are looked up in TMDB season lists, newest season first, stopping once a season ended before the date; without a key they use TVmaze `episodesbydate`. Two episodes on one date leave the file in Pending. An explicit `{tmdb-…}` show id resolves these the same way. Without a key it still files numbered episodes, multi-episode files included; an absolute number or date there waits in Pending, where it used to be filed as S01E01.
  - **One item per episode.** A file holding several episodes gets an item for each: `catalog::add_item_for_object` adds the item with a primary media file copying the file's stream details. On re-identify, an item already filed as one of the episodes keeps it, and an episode held by a manual or locked item is left alone, so no duplicates appear.
  - **The extras guard.** The guard that keeps a show's extras out of Movies when its sibling files are episodes now counts only numbered, confident episodes. A dated recording in `Downloads` had been blocking every film next to it.
- `prism_media` clients:
  - `TmdbClient::{get_season_episodes, alternative_titles, find_by_external_id}` and `TmdbTvDetails::seasons`.
  - `TvMazeClient::{episode_numbers, episode_on_date, akas, lookup_show}`.
  - `select_confident_match_for` (a match judged against the query that was searched) and a public `score_candidate`.
- Benchmark mock:
  - TMDB `/movie|tv/{id}/alternative_titles` and TVmaze `/shows/{id}/akas` answer with the catalog's original and alternate names, as the real APIs do.
  - A generated air date no longer repeats a date the catalog lists for another episode. The Tonight Show had two episodes on 2023-02-01, and with that collision either answer would have been a guess.
- Decisions:
  - **Keyless folder names.** Without a key nothing can check a folder's name, so two films whose folder holds a nickname (`LOTR Two Towers (2002)`, `Terminator 2 (1991)`) are filed under the folder's name in keyless mode: 2 wrong, against 12 before. With a TMDB key both are right, since the folder's name isn't confident and the file's is.
  - **Country tags.** `(UK)` and `(US)` stay in a show's name, so the three The Office files stay in Pending rather than guess between the 2001 and 2005 shows.

**Verification:**
- `cargo test -p prism-media` (67 unit tests and 8 more in its test binaries) includes 12 parser tests, one per pattern: multi-episode, anime and absolute numbers, daily shows (including a non-date, and recordings staying in Pending), season-folder numbers, show folders, specials, stacking and id tags, movie folders, scene names and years, and title comparison.
- `crates/prism-worker-lib/tests/episode_names_test.rs` (new; mock TVmaze, no key):
  - `Friends.S01E01-E02.mkv` becomes two episode items.
  - `[SubsPlease] Sousou no Frieren - 12` is matched through the show's AKAs as S01E12.
  - `[HorribleSubs] Shingeki no Kyojin - 28` in `Attack on Titan/` becomes S02E03.
  - `The.Daily.Show.2024.03.14` becomes S29E45 by its air date.
  - A library re-identify keeps the same two item ids for the Friends file.
- `tests/e2e/run_phase6_web_e2e.py` section `episode_names`: `Starbound.S01E03-E04.Double.Feature.webm`, with no NFO, sits in the show's `{tmdb-…}` folder with no TMDB key. It is filed as S01E03 and S01E04 on one file, both rows show on the show's page, and S01E04 plays the six-second file.
- Full `cargo test -p prism-worker-lib`, `prism-db` and `prism-cli` suites pass. Clippy `-D warnings --tests` is clean on `prism-media`, `prism-db`, `prism-worker-lib` and `prism-cli`.
- Benchmark, Cycle 0 → Cycle 3 (TMDB key / keyless where they differ). Only video changed; `baseline.json` now holds these counts:

| Kind | Files | Correct | Incomplete | Pending | Wrong |
|---|---:|---:|---:|---:|---:|
| episode | 78 | 34 → 75 | 5 → 0 | 39 → 3 | 0 → 0 |
| movie | 84 | 65 / 63 → 84 / 78 | 0 / 4 → 0 / 4 | 19 / 5 → 0 / 0 | 0 / 12 → 0 / 2 |
| pending | 36 | 27 / 24 → 27 / 27 | 0 | 0 | 9 / 12 → 9 / 9 |
| **All** | **364** | **207 / 202 → 267 / 261** | **17 / 21 → 12 / 16** | **91 / 77 → 36 / 36** | **49 / 64 → 49 / 51** |

  The remaining video misses are the 3 The Office files (country tags), 14 extras that wait for Cycle 4, and the 4 keyless films with no year anywhere, which keyless mode can't learn.

### Cycle 4: Video probing, extras and missing episodes
**Delivered:**
- **S3 video probing.** Video on S3 is probed at identification, the way Phase 5 Cycle 2 probed audio and books (`analysis::materialize_probe_copy`, `identifier::probe_s3_video`). The temp copy is a sparse file of the full size holding the first and last 16 MiB, decrypted through `read_file_range`, so ffprobe finds an MP4 index at either end without the whole film being downloaded. Files of 32 MiB or less are copied whole. The copy is deleted after ffprobe, and no trickplay is made from it. The duration feeds the runtime tie-break below.
- **Extras.** A file the parser reads as an extra is now attached to its film or show instead of waiting in Pending:
  - `ItemKind::Extra` is a `media_items` row with `item_kind = 'extra'`, `parent_id` set to the film or series, and its label in `external_ids.extra_label`. It needs no schema change. It inherits the parent's rating through `media_item_effective_ratings`, so kids limits apply to it.
  - `prism_media::describe_extra` names the extra and finds its title's folder. The label comes from the anime tag (`NCOP1` is "Creditless opening 1"), then a suffix (`-trailer`, `-featurette`), then the nearest extras folder (`Featurettes/`, `Behind The Scenes/`), then a phrase in the name, else "Extra". The title's folder is the path with trailing extras and season folders removed.
  - `identifier/extras.rs`: the parent is the one matched film or show with a file in that folder. A folder holding two titles, or none yet, leaves the extra in Pending. When a film or show is matched later, by a scan or by hand, the extras waiting in its folder are attached then (`adopt_waiting_extras`). Samples (`Sample/`, `-sample`) are never attached.
  - The detail DTO has `extras`. The summary's subtitle is the label. Extras are left out of child lists, child counts and search.
  - Web: an Extras row on the film page (after the cast) and the show page (after Episodes). Each card plays the extra and shows its label.
- **Ties between same-named titles** (`identifier/video.rs`):
  - **Country.** A country tag in a show's name (`The Office (UK)`, `[US]`, a bare trailing `US`/`UK`) now drives the choice. The tag is taken out of the search name, and candidates whose `origin_country` doesn't match are dropped. TMDB gives `origin_country`; TVmaze gives the network's or web channel's country. When the best remaining candidate has no country and another candidate has the same name, the file waits in Pending.
  - **Episode exists.** When several shows share a name and only one of them has the file's season and episode, that one is chosen (TMDB season episode counts, TVmaze episode lists).
  - **Runtime.** A feature-length film with no year anywhere is matched by running time. It needs every same-titled candidate to have a known runtime, and exactly one within 6% or 4 minutes of the file (whichever is larger).
- **Missing episodes.**
  - Migration `0014_provider_season_episodes.sql` caches each provider season's episode list (`provider`, `show_id`, `season_number`, `episodes`, `fetched_at`). The first episode filed into a season claims a refresh when the cached list is over seven days old (`INSERT … ON CONFLICT … WHERE fetched_at < NOW() - 7 days`), so one worker fetches it. A failed fetch is retried on the next episode filed. TMDB is asked for one season; TVmaze's episode list fills every season at once.
  - `GET /api/v1/items/{id}/missing-episodes` (series or season) lists episodes that have aired, in seasons the library holds, that the library doesn't have. Unaired episodes and seasons with no files are left out.
  - Web: the show page puts missing episodes in their place among the season's episodes, with a dashed "Missing" thumbnail and the air date. "Hide missing" and "Show N missing episodes" toggle them. Identification events refresh the page.
- Decisions:
  - Country tags are now used, so the three The Office files are matched (Cycle 3 left them in Pending).
  - An extra is attached only when its folder holds exactly one title, so a `Downloads` folder with several films never gives a trailer to the wrong one.
  - Missing episodes cover only seasons you hold and only aired episodes, so a show you keep one season of doesn't list every other season as missing.

**Verification:**
- `crates/prism-worker-lib/tests/extras_missing_test.rs` (new; mock TVmaze and TMDB):
  - `extras_missing_episodes_and_same_named_shows`:
    - A film's `Behind The Scenes/` clip and `-trailer` become its extras, labelled. Its `-sample` stays in Pending.
    - A show's featurette becomes the show's extra. The show's children are only its seasons, and search finds no extras.
    - The series and the season both list exactly S01E02 "Chapter 2" (aired 2019-01-08) as missing. S01E04, airing in 2099, is not listed.
    - `The Bureau (UK)` is matched to the British show, and `The Bureau` S03 to the American one, the only one with a third season.
    - An extra whose film isn't there yet waits in Pending and is attached when the film arrives.
  - `same_named_films_without_a_year_are_told_apart_by_running_time`: two yearless `Dune.mkv` files of 137 and 155 minutes are matched to 1984 and 2021.
- `s3_ingest_test.rs` (Docker MinIO) adds a 6-second MP4 of over 33 MiB with its index at the end, uploaded encrypted. It is probed at identification (duration, h264, 640 wide), and the worker's temp folder is empty afterwards.
- `cargo test -p prism-media` adds parser tests for country tags and for extras' labels and title folders.
- `tests/e2e/run_phase6_web_e2e.py` section `extras_missing`, against a mock TVmaze:
  - Comet Watch has episodes 1 and 3. The show page lists E01, then E02 "Perihelion" as missing, then E03. E04, not yet aired, is not listed.
  - The toggle hides and shows the missing episode.
  - The show's featurette plays from its Extras row, and the film Lumen has its trailer in Extras.
  - Screenshots `show-missing-and-extras` and `movie-extras`, at desktop and phone, light and dark.
- Full `cargo test` for `prism-core`, `prism-protocol`, `prism-media`, `prism-db`, `prism-worker-lib` and `prism-cli`. Clippy `-D warnings --tests` is clean on all of them. `pnpm typecheck`, `pnpm test` and the web build pass.
- Benchmark, Cycle 3 → Cycle 4 (TMDB key / keyless where they differ). Wrong is unchanged in every kind. `baseline.json` now holds these counts:

| Kind | Files | Correct | Incomplete | Pending | Wrong |
|---|---:|---:|---:|---:|---:|
| episode | 78 | 75 → 78 | 0 | 3 → 0 | 0 |
| extra | 14 | 0 → 14 | 0 | 14 → 0 | 0 |
| movie | 84 | 84 / 78 | 0 / 4 | 0 | 0 / 2 |
| **All** | **364** | **267 / 261 → 284 / 278** | **12 / 16** | **36 → 19** | **49 / 51** |

  Every video file in the benchmark is now right, except the 4 keyless films with no year (incomplete) and the 2 keyless nickname folders from Cycle 3. Samples count as `ignore` and stay in Pending.

### Cycle 5: Audiobook, podcast and lyrics metadata
**Delivered:**
- **Audiobook names** (`prism_media::parse_audiobook_path`). The path is read the way Audiobookshelf reads it:
  - Folders `Author/Title/` and `Author/Series/Title/`. Generic folders (`Audiobooks`, `Unabridged`, `CD 1`) are skipped.
  - In a name: `Author - Title`, `Title by Author`, `Series N - Title`, `Book N - Title` (the series is the folder above), `YYYY - Title`, `[B0…]` (an ASIN), `(Narrated by X)` and `{X}` (the narrator).
  - When both sides of `X - Y` look like a person's name, the order is marked as a guess (`external_ids.prism_order_guess`) and the online job also tries it the other way round.
  - Tags still win. The parsed name only fills fields the tags left empty.
- **Audiobook lookup** (`online_match/listen.rs`), on the online lane:
  - A book with an ASIN goes straight to Audnexus (`/books/{asin}`).
  - Otherwise Audible's public catalog search (`/1.0/catalog/products`, no key) finds the ASIN by title and author, and `metadata_match::judge_audiobooks` decides. The title must be ≥ 0.95 similar, by a shared author (or, when the book has no author, every candidate must share one). A whole book's length (30 minutes or more) picks the one edition within 3% or 5 minutes.
  - When Audible has nothing, Open Library is asked under the same rule. It gives the author, the work's first year and its cover.
  - The book gains its author, series and position, and summary. Edition values (narrator, ASIN, publisher, release year, cover and chapters) are written only when the edition is certain: one length match, or every match with the same narrators.
  - A single file with one chapter or none takes Audnexus's chapters (`/books/{asin}/chapters`) when the runtimes agree within 1% or a minute.
  - The lookup key (title, author, ASIN and chapter count, normalized) is stored in `external_ids.prism_listen_lookup`, so a rescan of an unchanged book asks nothing again.
- **Podcasts** (`prism_media::parse_podcast_path`, `clean_episode_title`):
  - The show is the tag album, else the nearest folder that isn't generic or a season.
  - Episode titles drop the show's name or initials (only before a separator, number or date), dates (kept as the published date), and `S01 Episode 01`, `Show 68`, `#400`, `Ep` and bare `N -` prefixes. The numbers become the episode and season.
  - iTunes podcast search (`media=podcast&entity=podcast`) is judged by `itunes::judge_podcast`: the exact name, else the only candidate that holds every word of a name of two or more words. A match sets `show_name`, `external_ids.itunes_podcast` and the show's artwork (fingerprint `itunes:podcast:{id}`, downloaded once per show).
  - Answers, including "nothing", are cached for 30 days in `provider_lookups` under the show's name and the folder's name, so a show's 200 episodes cost one search.
- **Lyrics** (`online_match/lyrics.rs`, job `fetch_lyrics`):
  - A matched or tagged track with no `.lrc` and no embedded lyrics asks LRCLIB (no key). It uses `/api/get` with artist, title, album and length when the album and length are known; otherwise, or on a 404, `/api/search`, taking only the same title by the same artist within 2 seconds.
  - Synced lyrics are preferred over plain. An instrumental answer stores nothing.
  - A miss is not asked again for 30 days (`lyrics_checked_at`).
  - `lyrics_source` is `file` or `lrclib`. Lyrics from the file always win, and a rescan never replaces them.
  - `fetch_lyrics` shares the online lane but is claimed after `enrich_metadata`, so lyrics never hold up matching.
- **Providers** (`prism-media`): `AudibleClient`, `AudnexusClient` (moved out of `openlibrary.rs`, now with chapters), `LrclibClient`, and iTunes `find_podcasts`. All go through `prism_media::polite` (one request per 1.1 s for Audible, Audnexus and LRCLIB) with the generic User-Agent. `PRISM_AUDIBLE_API_BASE_URL` and `PRISM_LRCLIB_API_BASE_URL` join the mock overrides.
- Migration `0015_listen_metadata.sql`: `provider_lookups (provider, lookup_key, result, fetched_at)`, plus `music_track_details.lyrics_source` and `lyrics_checked_at`. Existing lyrics are marked `file`.
- Web:
  - The audiobook page lists the series as "Series, Book N" next to the narrator.
  - The lyrics panel says "Lyrics from LRCLIB" under fetched lyrics.
  - The song's detail DTO has `track_meta.lyrics_source`.
- Decisions:
  - Audible's catalog search is the keyless way to find an ASIN; Audnexus only looks one up.
  - The lookup never sends an audiobook to Pending. A book that isn't matched keeps what its tags and path gave it, and only a confident match is applied.
  - Edition values wait for a certain edition, so an abridged or differently narrated edition never lends its narrator, cover or chapters to the file on disk.
  - A podcast takes the directory's name for its show, so a `Hardcore History/` folder shows as "Dan Carlin's Hardcore History".

**Verification:**
- `crates/prism-media/tests/listen_providers_test.rs` (new; mock server): Audible search, Audnexus chapters, LRCLIB `get` and `search`, and iTunes podcast search parse as expected.
- `cargo test -p prism-media` adds tests for audiobook paths (folders, `by`, series, years, ASINs, narrators, guessed order), podcast titles (show names, initials, dates, episode markers), `judge_audiobooks` (editions by length and narrator, the author rule) and `judge_podcast`.
- `crates/prism-worker-lib/tests/listen_metadata_test.rs` (new; mock Audible, Audnexus, Open Library, iTunes and LRCLIB):
  - `Andy Weir - Project Hail Mary [B08G9PRS1K].m4b` (120 seconds) gains its narrator, ASIN, year, cover and Audnexus's three chapters.
  - `The Hobbit.m4b`, with two editions narrated differently, gains its author and series (Middle-earth) but no narrator, ASIN or year.
  - `Atomic Habits - James Clear.m4b`, a guessed order, is matched the other way round, retitled, and placed in its series.
  - `Obscure Book.m4b`, unknown to Audible, takes its author and year from Open Library.
  - Two episodes in `Hardcore History/` named `Show 68 - …` and `Show 69 - …` are filed as episodes 68 and 69 of "Dan Carlin's Hardcore History", with one iTunes search and one artwork download.
  - Lyrics: Hello gains synced lyrics from LRCLIB (`lyrics_source = "lrclib"`, also in the detail API), an instrumental gains none, and Yellow keeps its `.lrc` without asking LRCLIB.
  - A rescan of the library asks for no podcast, lyrics, artwork or Open Library lookups again, and the Audnexus chapters survive it.
- `tests/e2e/run_phase6_web_e2e.py` section `listen_metadata`, against a mock Audnexus, iTunes and LRCLIB:
  - The audiobook page shows "Narrated by Theo Lark", "Orbit Cycle, Book 1", the cover and "Chapters (3)".
  - The podcast episode is filed under its show's name, with its artwork and number 12.
  - Playing a song shows its synced lyrics with "Lyrics from LRCLIB".
  - Screenshots `audiobook-from-audnexus` and `lrclib-lyrics`, at desktop and phone, light and dark. The whole phase 6 E2E passes.
- Full `cargo test` for `prism-core`, `prism-protocol`, `prism-media`, `prism-db`, `prism-worker-lib` (with Docker MinIO and an external Postgres), `prism-worker` and `prism-cli`. Clippy `-D warnings --tests` is clean on all of them. `pnpm typecheck`, `pnpm test` and the web build pass.
- Benchmark, Cycle 4 → Cycle 5 (TMDB key / keyless where they differ). Wrong falls in every kind this cycle touches and rises in none. `baseline.json` now holds these counts:

| Kind | Files | Correct | Incomplete | Pending | Wrong |
|---|---:|---:|---:|---:|---:|
| audiobook | 23 | 5 → 23 | 8 → 0 | 0 | 10 → 0 |
| podcast | 16 | 8 → 16 | 0 | 0 | 8 → 0 |
| track | 54 | 41 → 44 | 3 → 0 | 2 | 8 |
| **All** | **364** | **284 / 278 → 313 / 307** | **12 / 16 → 1 / 5** | **19** | **49 / 51 → 31 / 33** |

  The three tracks were incomplete only because they had no lyrics. Provider requests in one TMDB run: Audible 16, Audnexus 16 books and 10 chapter lists, iTunes podcasts 13, LRCLIB 50 `get` and 47 `search`.

### Cycle 6: Review tools
**Delivered:**
- **Metadata editor** (`PATCH /api/v1/items/{id}/metadata`, `routes/item_edit.rs`):
  - Every field is optional, and `null` clears it. Title, year and overview are shared. Each kind adds its own: movie and show the original title; audiobook and ebook the author and series (audiobooks also the narrator); album the artist; song the artist and track and disc numbers; podcast episode the show and its season and episode numbers. A field of another kind is a 400 ("artist isn't a field of audiobooks").
  - An album's new title or artist carries to its songs' album name and album artist.
  - An edit locks the item (`metadata_locked`) unless the request says `locked: false`, so Rescan all and online matching leave it alone. A request with only `locked` locks or unlocks.
  - It runs in one transaction, sends `ItemIdentified` on the event socket and returns the item's new detail (which now carries `metadata_locked`).
- **Artwork** (`GET` and `POST /api/v1/items/{id}/artwork`):
  - The pictures are offered by the catalogs the item is matched in: TMDB images (posters and backdrops), TVmaze show images (posters and backgrounds, not banners), the Cover Art Archive for a MusicBrainz release, Deezer and iTunes album or podcast covers, Audnexus for an Audible book, and Open Library's work covers.
  - `POST` fetches one of them and caches it like any artwork. Only a URL the last `GET` offered (kept a day in `provider_lookups`) is fetched, so the worker never downloads an address a client made up.
  - An upload goes through the existing `POST /api/v1/images`. The editor saves either kind as `poster_artifact_id` or `backdrop_artifact_id`.
- **Fix match** (`POST /api/v1/items/{id}/identify`, from every detail page):
  - A show re-files every episode under the picked show (`identifier::refile_series`), keeping season and episode numbers. Its extras move too, the new show is locked, and the old show and seasons are deleted once empty.
  - Owned media keeps Prism's own `prism_*` keys in `external_ids` and replaces the catalog ids, and keeps chapters, abridged, DRM and format. The candidate's `person` (new on `IdentifyCandidateDto` and `IdentifyItemRequest`) sets the author or artist.
  - An album takes the new artist, and its songs follow. A MusicBrainz album takes its Cover Art Archive cover, and an Open Library book its work's cover. Covers are looked up by id, never taken from the client.
  - An audiobook searches Audible first, then Open Library. Picking an Audible book applies its Audnexus details in full, replacing what was there.
  - A podcast searches the iTunes directory, plus a "File it under this name" choice for a show the directory doesn't list. Either renames the show for all of its episodes. An iTunes pick also sets the directory id and artwork, and locks the episodes.
  - Without a TMDB key, the TV search now uses TVmaze, so a keyless worker can still fix a show.
- **Pending bulk actions**:
  - `GET /api/v1/pending` gives each file a `group_key` and `group_label`. A show's episodes group by the show's comparable name (with the season and episode the name gives); songs group by album tag and artist, or else by folder. A song whose "album" is its own title (an untagged single) goes by folder.
  - `POST /api/v1/pending/apply-suggestions` accepts the named (file, suggestion) pairs.
  - `POST /api/v1/pending/identify-group` names a group's files as one title. Each episode is filed under the show with its own season and episode, and a file with no episode number is reported as failed.
  - Both take at most 500 files and answer `{identified, failed: [{source_object_id, error}]}`, so one bad file doesn't stop the rest.
- **Web**:
  - The title menu (`…` next to Play) on movie, show, album, audiobook and podcast pages, and on book cards, has Edit details and Fix match. It is shown only on the main profile.
  - The editor shows the kind's fields, the catalog's posters and backdrops next to the current one, Upload, and the lock switch. Editing a field turns the lock on, unless you set it yourself.
  - Fix match opens the Identify search for the title's kind. After a show is re-filed or a podcast renamed, the page moves to the new title.
  - Pending lists groups under their name and file count. A group can accept its suggestions ("Accept 2") or, for a show, be identified at once ("Identify show"). "Accept N confident" accepts every suggestion that is at least 80% sure. The toast names the first failure.
- Decisions:
  - Editing locks by default: someone who fixed a title by hand doesn't want the next rescan to undo it.
  - The worker only fetches artwork the catalogs offered for this item, to avoid server-side request forgery through the picker.
  - A show is fixed as a whole (all its episodes), because fixing one episode at a time leaves the show split.
  - Books keep their reader on a click, so their Edit details and Fix match sit in a menu on the card rather than on a page.
  - No migration: `metadata_locked` already existed, and the offered artwork lives in `provider_lookups`.

**Verification:**
- `crates/prism-worker-lib/tests/review_tools_test.rs` (new; mock TVmaze, Audnexus and Audible):
  - Editor: an audiobook's title, author, narrator and series are saved and locked. Artwork offers Audnexus's cover, and an un-offered URL is refused (400). `artist` on an audiobook is refused. An uploaded picture becomes the cover. An edit with `locked: false` stays unlocked.
  - Fix match: the TV search finds TVmaze shows without a TMDB key. A show re-filed under another one moves both episodes (keeping their numbers) and its featurette, is locked, and the old show is gone.
  - Pending: `night.bazaar.s01e01`–`e03` share one group ("night bazaar") with their season and episode. Accepting the third file's suggestion in bulk files it, while an unknown suggestion in the same request is reported as failed. `identify-group` files the other two under Night Market, each with its own episode.
  - Rescan all keeps the locked edits and redoes the unlocked one. `{locked: false}` unlocks.
- `cargo test -p prism-worker-lib --lib routes::pending`: episodes group by show across folders and name styles; songs by album and artist, else by folder; an untagged single by folder.
- `apps/web`: `editFields.test.ts` (only changed fields are sent, empty means `null`, numbers are checked, the title is required) and `pendingGroups.test.ts` (grouping, episode order, one pick per file, the failure toast).
- `tests/e2e/run_phase6_web_e2e.py` section `review_tools`. The mock TVmaze knows two shows called "The Lamplighters", and the mock iTunes knows three untagged songs:
  - Pending shows "Lighthouse Keepers · 2 files" and "Downloads · 2 files". "Accept 2" files the folder's songs, then "Accept 1 confident" the last one, each under its iTunes artist and album.
  - "Identify show" files both episodes under The Lamplighters (2010) with their episode names.
  - On the show's page, Fix match re-files it under The Lamplighters (2021). The page follows it, its episodes are renamed, and it is locked.
  - Edit details puts the catalog's second poster on the show.
  - The film Lumen gets a new title and summary and an uploaded backdrop, and is locked.
  - The E2E now prints any failed request. Screenshots `pending-groups`, `identify-show-group`, `title-menu`, `metadata-editor-show`, `metadata-editor-film` and `edited-film`, at desktop and phone, light and dark. The whole phase 6 E2E passes.
- Full `cargo test` for `prism-protocol`, `prism-media`, `prism-db` and `prism-worker-lib` (with Docker MinIO and an external Postgres): 203 passed. Clippy `-D warnings --tests` is clean on the workspace. `pnpm typecheck`, `pnpm test` and the web build pass.
- Benchmark: unchanged at TMDB 313 correct / 1 incomplete / 19 pending / 31 wrong, keyless 307 / 5 / 19 / 33. Ingest only changed for picked matches. One of three runs had the Heat trailer waiting in Pending in keyless mode (a timing flake in extras adoption; wrong didn't change). The other two matched the baseline exactly.

### Cycle 7: Resume on launch and link renewal
**Delivered:**
- **Link renewal** (`POST /api/v1/playback/session/{id}/renew`, `routes/playback.rs`):
  - The worker keeps each opened session in `LivePlayback` (`dashboard.rs`) with its file. Renewing signs a fresh link for the same file with the same decryption parameters. Sessions unused for 12 hours are forgotten.
  - The worker re-checks what opening a session checks:
    - The session must belong to the user (else 404, "start a new one"), on the same profile (403), for a file delivered straight from S3 (400).
    - The user must still have the library (403), and the profile must still be allowed the title (404 once a Kids limit hides it).
    - A signed-out session fails sign-in (401).
  - `PRISM_PLAYBACK_LINK_TTL_SECS` sets the links' lifetime: two hours by default, at least 10 s.
- **Renewing in the players** (`packages/player` `linkRenewal.ts`, web `lib/linkRenewal.ts`):
  - A link is renewed a tenth of its lifetime before it expires (at least 3 s, at most 5 min ahead). When the timer couldn't run (a long pause, a sleeping laptop or a hidden tab), it is renewed before playback goes on: on play, when the page shows again, or when the old link fails mid-stream.
  - The video and audio players swap the new link in and keep the position, speed and play state. The desktop's loopback decryptor gets a new local URL, and mpv reloads at its position (paused if it was). A file decrypted into memory up front needs no renewal.
  - The PDF and comic readers read pages through `renewingFetch`. A due link is renewed before a read, and a read the old link refuses is renewed and tried once more. A plain S3 PDF now loads through the same range transport as an encrypted one.
- **Resume on launch** (issue #1):
  - Migration `0016_launch_state.sql`: `launch_states (user_id, profile_id, profile_key, device_id, platform, state, client_updated_at, updated_at)`, keyed by profile and device.
  - `GET /api/v1/me/launch-state?device_id&platform` returns this device's state, else the newest from the same platform, else the newest from any device, else `null`.
  - `PUT /api/v1/me/launch-state` follows newest-wins by the device's clock, never later than the worker's. A state must be an object of at most 64 KiB.
  - The web app (also the desktop and mobile shells) keeps, per profile and device: the mode, section and detail pages; the audio bar's queue (up to 200 entries around the current one, cut down further to fit), spot, speed, shuffle and repeat; and the video (with its spot) or book in front.
    - It saves locally at most once a second, and to the worker at most every 15 s while it changes. It also saves as the page is hidden or closed, with a `keepalive` request. The video player saves its progress on `pagehide`, so a reload keeps the exact spot.
  - On launch, once the session's profile is known, the app restores its own copy. With none, it uses the worker's, unless the app was used while that loaded.
    - Audio and a video that were playing come back paused 5 s earlier, and paused ones where they were, so repeated reloads don't creep back.
    - A book reopens at its saved page, after any page turn still queued offline is sent.
    - The older single audio spot (`prism_audio_resume_v1`) is taken over once.
  - Switching profile saves where the old profile was (on the worker too, under its own session) before the switch, then restores the new profile's state.
  - Settings > General > Startup has "Open where I left off", on by default and kept per device. Turned off, a launch opens no pages, player, book or audio bar (the mode and section still come back, as before), and the state is still saved for when it's turned back on.
  - The video header says Paused rather than Playing while it is paused.
- Decisions:
  - The worker stores the state as the client gives it. Only the client reads it, and the client checks it on load and drops what it doesn't understand.
  - A device with its own copy never takes another device's newer one: each device opens where it was. Remote control of other devices came in [Phase 7](./PHASE_7.md).
  - A restored video or song doesn't start by itself.
  - Readers renew on demand rather than on a timer: they read only when a page is turned.

**Verification:**
- `crates/prism-worker-lib/tests/launch_and_renew_test.rs` (new; external Postgres and Docker MinIO):
  - Launch states: two devices and platforms, the fallback order, newest wins, a device clock ahead of the worker capped, a Kids profile kept apart, and bad device ids, platforms, non-objects and oversized states refused (400).
  - Renewal: a worker stream (400) and an unknown session (404) are refused. An encrypted MinIO link is renewed into a new two-hour link that still reads and decrypts to the clip. Another user (404) and another profile (403) are refused. The Kids profile renews its own session until a rating limit hides the title (404). A signed-out session gets 401, while the owner's still renews.
- `packages/player` `linkRenewal.test.ts`: the margin, when renewal is due, and `renewingFetch` (fresh links read as they are, a due one is renewed first, a refused read is renewed and retried, other URLs pass through).
- `apps/web` `launchState.test.ts`: the 5 s rewind only for what was playing, pages kept without their summaries, one state per profile, malformed states dropped field by field, and a 2000-entry queue cut down around its current song to fit 60 KB.
- `tests/e2e/run_phase6_web_e2e.py`:
  - Section `resume_on_launch`:
    - A film played 12.2 s in comes back after a reload paused at 7.2 s, on its page in Watch > Movies.
    - A song played 12.2 s in comes back paused at 6.9 s on its album's page in Listen > Browse (the audio bar's spot is a quarter-second behind the element).
    - A book turned to chapter two reopens there in Read > Library, with the song still paused in the bar.
    - A new browser with nothing saved gets the same book, page and song from the worker.
    - With "Open where I left off" turned off, a reload keeps Read > Library but opens no book or audio bar.
  - Section `link_renewal`: Docker MinIO behind a plain S3 source, and the worker handing out 20 s links. A film plays from MinIO to 26 s with one renewal, the source swapped and no error, while the first link is refused (403) by then.
  - Each other browser in the E2E starts from its own launch state, so one section's open player doesn't follow the next one in. The Phase 2–5 web E2E suites turn "Open where I left off" off in their browsers (`without_resume` in `run_phase2_web_e2e.py`).
  - Screenshots `resume-film-paused`, `resume-album-paused`, `resume-book-reader` and `settings-resume-off`, at desktop and phone, light and dark.
- Full `cargo test` for `prism-protocol`, `prism-db` and `prism-worker-lib` (with Docker MinIO and an external Postgres): 119 passed. Clippy `-D warnings --tests` is clean on those crates. `pnpm typecheck`, `pnpm test` and the web build pass. The whole phase 6 E2E passes.
- `run_web_e2e.py` and the Phase 2, 4 and 5 web E2E suites pass with the switch off. Phase 3 passed on its third run. The first run failed its encrypted-S3 party spread check (931 ms against 300 ms; it measured 269 ms and 3 ms on the reruns).
  The second run failed the audiobook bookmark check: picking the audiobook after the last song had ended restarted that song from 0 while the audiobook's session loaded, so the test read the song's position. This was already on main and is fixed in Cycle 8.
- No identification change, so the benchmark wasn't rerun.

### Cycle 8: One scrub bar
**Delivered:**
- **`Scrubber`** (`packages/ui` `components/scrubber.tsx`; its arithmetic in `lib/scrub.ts`): one scrub bar for every player.
  - Drag with a mouse, finger or pen: the playhead follows, and a bubble shows the time under it (the trickplay frame on video). It seeks once, on release. A tap jumps. A drag the browser cancels doesn't seek.
  - A hovering mouse previews without seeking. Touch has no hover.
  - Keys: arrows move 5 s (30 s with Shift), Page Up and Down a tenth of the length, Home and End to either end. It is a `role="slider"` read out as "0:16 of 0:40".
  - Ticks: chapter starts on audio; intro, recap, credits and preview starts on video.
  - The hit area is taller than the line, more so on phones (24 px on the audio bar's edge, 32 px in Now Playing and on video). `touch-action: none` keeps the page from scrolling under a dragging finger.
  - Three looks: `line` (the audio bar's glowing edge), `sheet` (Now Playing, with a knob) and `overlay` (light on dark video).
- Where it's used:
  - The audio bar's top edge, replacing the click-only seek button (issue #1, "I can't scrub on audio tracks"). While dragging, the bar's clock shows where the playhead will land.
  - Now Playing, under the title, with elapsed and remaining time under it at every width. Phones had no seek bar there before.
  - The HTML5 video player's trickplay bar (`TrickplayScrubBar`), which now drags too, showing the frame under the pointer.
  - `MpvStage`, replacing its range input. The clock follows the drag, with trickplay frames when the video has them.
- Fix: picking a new audio entry after the last one had ended restarted the ended one from 0 until the new entry's session loaded (seconds on a slow worker). The player now keeps the old source paused until the new one's is in (`usePlayerEngine.ts`). This was the Phase 3 audiobook bookmark failure in Cycle 7.

**Verification:**
- `packages/ui` `scrubber.test.tsx` (10 tests):
  - The math: pointer to time clamped to the ends, key steps (Shift, page size, Home, End), ticks once each inside the bar, time labels.
  - The component: a finger drag follows, previews and seeks once on release; a tap jumps; drags past the ends stop there; a cancelled drag doesn't seek; only a mouse hover previews; the keyboard seeks and the slider's ARIA values are right; ticks render; the bar is inert until the length is known.
- `tests/e2e/run_phase6_web_e2e.py` section `scrubbing`:
  - Mouse drag on the audio bar from 10 % to 40 % of a 40 s song: mid-drag the bar is dragging, its bubble and the bar's clock read 0:16, and the song hasn't moved. On release it seeks to 16.0 s. ArrowLeft then goes back to 11.0 s.
  - Now Playing: a drag to 25 % shows 0:10 elapsed and seeks to 10.1 s on release.
  - Phone width with touch input (Chrome's touch events):
    - A finger drag on the audio bar to 70 % doesn't seek until lifted, then lands at 28.0 s. The page doesn't scroll.
    - A tap at 20 % jumps to 8.0 s.
    - A finger drag in Now Playing lands at 22.0 s. Its touch target is 32 px tall.
  - Video: the film's bar ticks the intro marker. Mid-drag it shows the trickplay frame for 0:21 while the film plays on at 0:13, and on release the film seeks to 21.0 s.
  - Screenshots, light and dark: `scrub-dragging` (desktop and phone, mid-drag), `scrub-now-playing` and `scrub-video`.
- The whole phase 6 E2E passes, as do `run_web_e2e.py` and the Phase 2–5 web E2E suites. Phase 5's trickplay check (frames on hover at 15 % and 80 %, click to seek) passes on the new bar. Phase 3's audiobook bookmark now lands at 2.4 s, the audiobook's own spot.
- `pnpm typecheck`, `pnpm test` (`packages/ui` 51 tests) and the web build pass. No Rust or identification change, so no cargo run or benchmark.

### Cycle 9: UI audit fixes and first-run setup
**Delivered:**
- **Cycle 0's screenshot defects:**
  - Phone Now Playing takes the whole screen (`MiniPlayer`, below 640 px): one surface over the page, the audio bar and the tab bar, washed with the artwork's color, with a chevron at the top to close it. The page's own cover no longer shows beside it, and the bar no longer cuts off Lyrics. Its seek bar came in Cycle 8.
  - Movies at phone and tablet widths: "All movies" has its own row with the filters under it, and the sort select keeps its direction button beside it. Wide screens keep one row.
  - Watch's podcast episode cards name their show (as Listen's rows do), or "Podcast", instead of the raw kind `podcast_episode`. No Watch card shows a raw kind any more.
  - Settings > Watch: Skip intros and Skip credits switches (the account's playback preferences, which the video player already used), and the player engine choice in the desktop app. Settings > Listen: volume leveling by track, by album or off. The empty Read page is gone.
  - Detail pages show a backdrop only when it fits (`heroArt.ts` `backdropFits`): it must be at least 1.2 times wider than tall, and at least 1280 px wide or 40% of the window, whichever is less. Otherwise (a poster served as a backdrop, a small or broken image) the page uses the cover hero, so nothing is stretched across a 1920 px hero.
  - Watch's focus ring is a neutral gray (`--accent-ring`) instead of its red, so the focused, empty invite field in Join a watch party doesn't look like an error. A disabled default button is muted gray at full opacity instead of a faded accent.
  - Phone EPUB contents and search open over a scrim, and a tap on it closes them.
  - Non-media files leave Pending (`DetectedKind::Other`, from `DetectedKind::from_file_name`): system files (`.DS_Store` and other dot files, `Thumbs.db`, `desktop.ini`), unfinished downloads (`.part`, `.!qB`, `.crdownload`), and playlists, rip logs, text, checksums, archives and databases (`.cue`, `.log`, `.m3u`, `.txt`, `.zip`, `.db`, …). Scans, uploads and `prism scan` use it; such files are listed with their storage but never probed, filed or counted as pending. A rescan reclassifies files an older scan called unknown.
- **Extras, Missing and the editor:** the Extras and Missing episodes sections came with Cycle 4 and Edit details and Fix match with Cycle 6, on every detail page; nothing was left for this cycle.
- **First-run setup** (`apps/web/src/features/setup/`). An admin on the main profile of a server with no libraries gets setup in place of the app, right after creating the account or on the first sign-in:
  1. Metadata: what Prism looks up and what needs a key. Movies need a free TMDB key for posters, summaries and cast; without one they keep the title and year from the file name until a key is added and the library rescanned. The key is optional and saved first, so the first scan uses it.
  2. Your media: a library's name and type and its first storage, a folder or an S3 bucket, with the same fields as Add storage (now `storageForm.tsx`, shared by both).
  3. First scan: files found, titles filed by kind, how many wait in Pending, and what the queue is doing, kept live. It's done once nothing is left to do now. Lookups waiting to retry a service that didn't answer don't hold it up; the done line says how many.
  "Open Prism" or "Set up later" puts it away on that browser (`prism_setup_done:<server>`). Another browser sees it only while the server still has no libraries. Like sign-in, it's in Prism's violet rather than Watch's red.
- **Fix: a Chromium renderer crash.** A detail page crossfaded the accent to the artwork's color with a CSS transition of `--accent` on `:root`, and the audio bar did the same on its own element for each song. Resizing the window during either fade (a phone turning as a page opens or a song starts, or the audit's screenshots) crashed the tab in Chromium, headless and full. `lib/accentFade.ts` now does both 450 ms crossfades a frame at a time (`setAccentVars`, and `useAccentVars` for the bar), starting from the current computed color and keeping a running fade when the same accent is set again. Elsewhere, and with reduced motion, the accent snaps.
- Test plumbing: the Phase 2–5 web E2E suites and `run_web_e2e.py` set up their servers through the API or Admin, so their browsers start plain, with no resume and no first-run setup (`without_resume` became `plain_start`). The phone screenshot helpers wait for the layout to settle after resizing, since Now Playing changes layout at phone width.

**Verification:**
- `tests/e2e/run_phase6_web_e2e.py`:
  - Section `audit_fixes`:
    - Settings > Watch: Skip intros saves to the account's playback preferences, and a browser gets no player engine choice. Settings > Listen: "Album" leveling saves and is still picked after a reload. There is no Settings > Read.
    - Watch: the focused invite field's ring isn't the red accent, while Listen's ring is its accent. The disabled Join button is at full opacity with the muted fill.
    - Movies at 390, 820 and 1280 px: the sort select and its direction button share a row, and below 1024 px the filters sit under "All movies".
    - A film's page: after a 400×400 backdrop is uploaded it shows the cover hero and no backdrop; after a 1920×1080 one, the backdrop fades in. Each time the window is resized while the page recolors, and again as an album's page opens and as its song starts.
    - Phone Now Playing covers the whole 390×844 screen, with no audio bar under it and nothing over it, and its chevron brings the bar back.
    - Phone EPUB contents open over a scrim (none on desktop), and a tap on it closes them.
  - Section `first_run_setup`, on a second, empty worker:
    - The account created on the sign-in screen goes straight to setup, with no app behind it. "Set up later" opens the app, and a reload doesn't bring setup back.
    - A second browser signing in gets setup again. Save is disabled until a key is typed, and the saved key shows as configured on the worker. Add library is disabled until a folder is given.
    - A folder holding two tagged songs, an EPUB, an unknown clip and six junk files (`.DS_Store`, `Thumbs.db`, `readme.txt`, a `.part`, a rip `.log`, an `.m3u`): the scan step reaches done with 10 files, 4 titles ("1 album, 2 songs, 1 book") and 1 to look at, the clip. The junk counts as neither.
    - "Open Prism" lands on Watch, a reload stays in the app, and the album is in Listen.
  - The crash: with the page's CSS transition put back, the section's page died at the second backdrop's resize. A later full run with only the page fixed died resizing while the bar faded. With both fixed, `audit_fixes` passed three runs in a row, and the four-width audit runs through detail pages without a crash.
  - Screenshots at desktop and phone, light and dark: `settings-watch`, `settings-listen`, `join-party`, `movies-filters` (phone and tablet), `detail-square-backdrop` and `detail-wide-backdrop` (1920 px), `now-playing-full` and `epub-contents` (phone). `setup-metadata`, `setup-media` and `setup-scan-done` at all four widths.
  - The whole phase 6 E2E passes (11 sections).
- `apps/web` `heroArt.test.ts` (4 tests: a wide, big-enough still; a portrait poster and a thumbnail on a wide window refused; a smaller window asks less, never more than 1280 px; an image with no size refused) and `accent.test.ts` (7 tests: snaps off detail pages; on one, fades a frame at a time and ends on the color itself; keeps a running fade for the same accent; fades on from where an interrupted fade had got to; snaps with reduced motion; fades the bar's element on its own; ring set and cleared). `prism-core` has 3 tests for `from_file_name`: system files and dot files, downloads, playlists, text and archives, and media and sidecars keeping their kinds.
- Identification benchmark (two identical runs, after a first run that scored Heat's folder before its files were processed): with a TMDB key, 325 correct, 1 incomplete, 7 pending and 31 wrong; keyless, 319, 5, 7 and 33. Non-media files went from 9 correct and 15 pending to 21 correct and 3 pending in both modes; the 3 left are sample clips. No kind has more wrong answers. `baseline.json` has the new ignore counts.
- UI audit (`scripts/ui-shots.py`) at all four widths: 248 screenshots per scheme, no page errors. Checked against Cycle 0's list: phone Now Playing, the Movies filters, Watch's podcast cards, Settings > Watch, the wide detail hero (the mock's poster-shaped backdrop now gives the cover hero), Join a watch party and phone EPUB contents. A phone retake after the podcast card change shows "Systems Live" under the episode. The remaining "2 pending" are a song and a clip that need a person.
- `cargo clippy -p prism-core -p prism-cli -p prism-worker-lib --tests -- -D warnings` is clean. `cargo test` on those crates: 120 passed; `s3_ingest_test`, `identify_and_import_test` and `sidecar_subtitles_test` pass against Docker MinIO.
- `pnpm typecheck`, `pnpm test` (`apps/web` 77, `packages/ui` 51, `packages/player` 82) and the web build pass. `run_web_e2e.py` and the Phase 2–5 web E2E suites pass on their first run.
### Cycle 10: Acceptance, docs and screenshots
**Delivered:**
- `tests/e2e/run_phase6_acceptance.sh` runs the Phase 5 acceptance (which runs Phases 1–4, with the Android, iOS Simulator and Apple TV builds and tests), then every Phase 6 check:
  - Clippy `-D warnings --tests` on the crates Phase 6 changed.
  - `launch_and_renew_test` and `s3_ingest_test` against Docker MinIO (link renewal, S3 video probing).
  - The Phase 6 worker suites (`events_test`, `profile_state_test`, `episode_names_test`, `extras_missing_test`, `listen_metadata_test`, `review_tools_test`, plus the updated `activity_test` and `offline_test`), `profile_state_migration_test`, `listen_providers_test`, and the `prism-media`, `prism-core` and `prism-worker-lib` unit tests.
  - The identification benchmark, TMDB key and keyless. It fails when any kind has more wrong answers than `baseline.json`, and prints its report.
  - `pnpm typecheck`, `pnpm test` and the web build, then all eleven sections of `run_phase6_web_e2e.py` against the rebuilt worker.
  - The disk budget and the cleanup audit: no `prism-test-*` Docker resources, no stray worker, relay or test Postgres processes, the test data removed and the working tree unchanged.
  - `PRISM_SKIP_PHASE5=1` skips the earlier phases while iterating, and `PRISM_P6_SHOTS=<dir>` keeps the E2E's screenshots.
- Docs:
  - `IDENTIFICATION.md`: the video, audiobook and podcast name rules (Cycles 3 and 5); searching, episodes and ties between same-named titles; S3 video probing; extras and missing episodes; the benchmark and its rule.
  - `SERVER_ADMIN.md`: S3 video probing (§1 still said video on S3 wasn't probed), per-profile state and newest-wins progress, which events each socket gets, and the Phase 6 migrations and tests.
  - `UI.md`: the Settings pages as they are now, resume on launch in place of the audio-only resume, the shared `Scrubber`, live cache updates and the offline progress queue.
  - `PLAN.md`: per-profile progress and `launch_states` in the data model, the Phase 6 routes, the filtered event socket and Phase 6's status.

**Final benchmark**, Cycle 0 → Cycle 10 (TMDB key / keyless where they differ):

| Kind | Files | Correct | Incomplete | Pending | Wrong |
|---|---:|---:|---:|---:|---:|
| audiobook | 23 | 5 → 23 | 8 → 0 | 0 | 10 → 0 |
| comic | 7 | 4 | 0 | 0 | 3 |
| ebook | 25 | 11 | 1 | 2 | 11 |
| episode | 78 | 34 → 78 | 5 → 0 | 39 → 0 | 0 |
| extra | 14 | 0 → 14 | 0 | 14 → 0 | 0 |
| ignore | 24 | 9 → 21 | 0 | 15 → 3 | 0 |
| movie | 84 | 65 / 63 → 84 / 78 | 0 / 4 | 19 / 5 → 0 | 0 / 12 → 0 / 2 |
| pending | 36 | 27 / 24 → 27 | 0 | 0 | 9 / 12 → 9 |
| podcast | 16 | 8 → 16 | 0 | 0 | 8 → 0 |
| subtitle | 3 | 3 | 0 | 0 | 0 |
| track | 54 | 41 → 44 | 3 → 0 | 2 | 8 |
| **All** | **364** | **207 / 202 → 325 / 319** | **17 / 21 → 1 / 5** | **91 / 77 → 7** | **49 / 64 → 31 / 33** |

Every kind has fewer or the same wrong answers as at Cycle 0: 49 → 31 with a TMDB key and 64 → 33 keyless. Correct went from 207 / 202 to 325 / 319, and Pending from 91 / 77 to 7. What's still wrong is music, ebooks and comics, which Phase 6 didn't take on (Cycle 0's findings):
- 9 junk files filed as media instead of waiting in Pending: six recordings such as `Track 07.mp3` and `Voice 001.m4a`, plus `book.epub`, `ebook (1).epub` and a scanned PDF.
- 8 tracks: a disc folder read as the album (3), placeholder tags winning over a good path, a `1-01` prefix kept, "- Remaster" and "(Official Video)" kept, and a single filed instead of its album.
- 11 ebooks titled from their file names with the author or noise left in, and 3 comics not titled as issues ("Batman 050 (2018) (Digital) (Zone-Empire)" for "Batman #50").
- Keyless only: the 2 nickname folders from Cycle 3. Its 4 films with no year anywhere are incomplete.

**Verification:**
- `bash tests/e2e/run_phase6_acceptance.sh`, un-skipped, on 2026-12-18:
  - Phases 1, 2 and 3 passed in full, each with a clean cleanup audit. Phase 4 passed through the tvOS Simulator build (TVOS.3).
  - It stopped at TVOS.4, the Apple TV on-screen smoke test. `xcodebuild` reported "CoreSimulator is out of date. Current version (1171.7.0) is older than build version (1174.21.0)", and then that no "Apple TV 4K (3rd generation) (at 1080p)" simulator matched.
- Everything after that step ran next:
  - Phase 4's web E2E (P4.10) passed.
  - `PRISM_SKIP_PHASE4=1 bash tests/e2e/run_phase6_acceptance.sh` passed. That covers Phase 5's checks (workspace clippy and `cargo test`, its MinIO suites, Vitest, the build, the plist checks and all seven Phase 5 E2E sections) and every Phase 6 check, each with a clean audit: no `prism-test-*` Docker resources, no stray processes, the test data removed and the tree unchanged.
  - Phase 6's cargo steps: 151 tests passed and none failed, with `launch_and_renew_test` and `s3_ingest_test` running against MinIO. Clippy was clean.
  - Vitest: `apps/web` 77, `packages/ui` 51, `packages/player` 82, `packages/api-client` 11 and `packages/mobile-native` 12.
  - The benchmark matched Cycle 9's counts exactly in both modes (the table above), and no kind went past `baseline.json`.
  - All 11 sections of `run_phase6_web_e2e.py` passed, and the disk check read 20 KiB.
- Screenshots: the run saved 118 (`PRISM_P6_SHOTS`), every Phase 6 screen at desktop and phone and the setup steps and detail heroes at tablet and wide, in light and dark. Checked against each cycle's notes: missing episodes and extras, the metadata editor, video scrubbing with its trickplay frame, phone Now Playing full screen while dragging, the EPUB contents scrim, and setup's done step at desktop and phone. While dragging on a phone, the scrub bubble sits over the source badge just above the bar, as a tooltip does.

**Integrated verification on 2026-12-23**

The full Phase 7 runner called `run_phase6_acceptance.sh` with all earlier
phases enabled. Phases 1–6 and their cleanup audits passed together, including
the Apple TV sign-in test on tvOS 27.0. The benchmark now has 364 correct
with the TMDB double and 360 correct without a key. The four incomplete
films have no corroborated year. Neither mode produced a wrong match.
See [Phase 7, Cycle 183](./PHASE_7.md#cycle-183-integrated-acceptance-through-phase-6)
for the later WebKit failure.

---

## 4. Deferred
- Everything already on Part B ([PHASE_4.md §4](./PHASE_4.md#4-deferred-to-part-b-after-hardware-testing), [PHASE_5.md §4](./PHASE_5.md#4-deferred-to-part-b-after-hardware-testing)).
- ~~Remote control across devices (see what plays elsewhere, steer it, move playback here).~~ Built in [Phase 7](./PHASE_7.md), Cycles 112, 115 and 116.

---

## 5. Completion Checklist
- [x] **Cycle 0:** identification benchmark with a baseline, UI screenshot audit.
- [x] **Cycle 1:** filtered, reconnecting event socket with live updates.
- [x] **Cycle 2:** per-profile progress, ratings and prefs; newest-wins progress; offline replay.
- [x] **Cycle 3:** video name parsing v2.
- [x] **Cycle 4:** S3 video probing, extras, missing episodes.
- [x] **Cycle 5:** audiobook, podcast and lyrics metadata.
- [x] **Cycle 6:** metadata editor, Fix match, Pending bulk actions.
- [x] **Cycle 7:** resume on launch; presigned-link renewal.
- [x] **Cycle 8:** one scrub bar for every player.
- [x] **Cycle 9:** UI audit fixes and first-run setup.
- [x] **Cycle 10:** `run_phase6_acceptance.sh` green, docs and screenshots.
