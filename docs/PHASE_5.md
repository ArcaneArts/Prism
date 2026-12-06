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
| Cycle 4 | Offline sync | `offline_devices.wifi_only`, `offline_devices.charging_only` |
| Cycle 9 | Listening | `user_item_prefs` (per user and item: playback speed, skip silence) |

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
_Pending._

### Cycle 3: Car playback without the app
_Pending._

### Cycle 4: Background offline sync on phones
_Pending._

### Cycle 5: libmpv engine
_Pending._ Starts with sidecar subtitle pickup in the scanner (see the Cycle 0 note), so the HTML5 player, cast links and mpv all get `.srt` / `.vtt` files.

### Cycle 6: Performance
Batch the summary enrichment on Listen, Read and search; split the web bundle so the player, readers, Admin and TV load on demand. Before and after numbers from the probe and the build.

### Cycle 7: UX fixes
Everything in the Cycle 0 defect list.

### Cycle 8: Search and seek-bar previews

### Cycle 9: Up Next, per-book speed and skip silence

### Cycle 10: Acceptance, docs and screenshots
`tests/e2e/run_phase5_acceptance.sh` and `tests/e2e/run_phase5_web_e2e.py`.

---

## 4. Deferred to Part B (after hardware testing)
- Everything in [PHASE_4.md §4](./PHASE_4.md#4-deferred-to-part-b-after-hardware-testing) that this phase doesn't replace.

---

## 5. Completion Checklist
- [x] **Cycle 0:** audit (four widths, both schemes, timing probe, bundle size) and this plan.
- [x] **Cycle 1:** custom Cast receiver decrypting on the device; configurable app ID.
- [ ] **Cycle 2:** AirPlay from Listen, native route picker, Now Playing metadata, handoff.
- [ ] **Cycle 3:** native car playback on Android Auto and CarPlay.
- [ ] **Cycle 4:** WorkManager and BGTaskScheduler offline sync.
- [ ] **Cycle 5:** libmpv sidecar subtitles, track switching, speed and volume.
- [ ] **Cycle 6:** performance fixes with before/after numbers.
- [ ] **Cycle 7:** UX fixes from the audit.
- [ ] **Cycle 8:** search and seek-bar previews.
- [ ] **Cycle 9:** Up Next, per-book speed and skip silence.
- [ ] **Cycle 10:** `run_phase5_acceptance.sh` green, docs and screenshots.
