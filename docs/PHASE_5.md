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

## 2. Data Model (`0011_phase5.sql`)

| Area | Tables / columns |
|---|---|
| Casting | `worker_config.cast_receiver_app_id` |
| Offline sync | `offline_devices.wifi_only`, `offline_devices.charging_only` |
| Listening | `user_item_prefs` (per user and item: playback speed, skip silence) |

Migrations 0001–0010 are never edited.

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

Lower value, not picked: sidecar subtitle upload (the worker already picks up `.srt` and `.vtt` files next to a video).

### Cycle 1: Custom Chromecast receiver
_Pending._

### Cycle 2: AirPlay
_Pending._

### Cycle 3: Car playback without the app
_Pending._

### Cycle 4: Background offline sync on phones
_Pending._

### Cycle 5: libmpv engine
_Pending._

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
- [ ] **Cycle 1:** custom Cast receiver decrypting on the device; configurable app ID.
- [ ] **Cycle 2:** AirPlay from Listen, native route picker, Now Playing metadata, handoff.
- [ ] **Cycle 3:** native car playback on Android Auto and CarPlay.
- [ ] **Cycle 4:** WorkManager and BGTaskScheduler offline sync.
- [ ] **Cycle 5:** libmpv sidecar subtitles, track switching, speed and volume.
- [ ] **Cycle 6:** performance fixes with before/after numbers.
- [ ] **Cycle 7:** UX fixes from the audit.
- [ ] **Cycle 8:** search and seek-bar previews.
- [ ] **Cycle 9:** Up Next, per-book speed and skip silence.
- [ ] **Cycle 10:** `run_phase5_acceptance.sh` green, docs and screenshots.
