# Prism — Phase 4 Implementation Guide & Checklist

> **Scope (Part A):** the [PLAN.md §10 Phase 4](./PLAN.md#phase-4--living-room-native-codecs--ecosystem-post-v1-horizon) feature set, as far as it can be built and proven on one Mac, headless or in a simulator: `prism-cli` backups and key escrow, Prometheus metrics, CBZ/CBR comics in Read, smart offline auto-sync rules, AirPlay and Chromecast, TV sign-in with a code, a 10-foot TV layout and an Android TV build, a native Apple TV app, an optional libmpv desktop player, and CarPlay / Android Auto for Listen.
> **Part B (after hardware testing):** validation on real Apple TV and Android TV boxes, Chromecast and AirPlay receivers, cars and head units, and phones syncing offline in the background (see §4).
> **Parent Blueprint:** [`docs/PLAN.md`](./PLAN.md) | **Prior Phases:** [`PHASE_1.md`](./PHASE_1.md), [`PHASE_2.md`](./PHASE_2.md), [`PHASE_3.md`](./PHASE_3.md)

---

## 1. Core Architectural Invariants (carried over and extended)

1. **Everything in [`PHASE_3.md` §1](./PHASE_3.md#1-core-architectural-invariants-carried-over--extended) still holds:** real PostgreSQL everywhere, server-side kids-profile limits, direct encrypted S3 with 0 worker media bytes, non-destructive analysis, and headless, offline tests that clean up after themselves.
2. **Kids-profile limits reach every new surface.** Offline plans, cast links, the car browse tree and TV clients go through the same SQL rating checks as the catalog.
3. **Documented exceptions to 0 worker media bytes:**
   - Casting: receivers can't send headers or run PrismCrypt, so a cast plays a short-lived signed worker URL (decrypted or transcoded on the worker).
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
- This document, migration `0010_phase4_ecosystem.sql` (0001–0009 are never edited).
- `prism-protocol::phase4` DTOs for device sign-in, metrics, offline sync, casting, car browsing and comics, registered in OpenAPI; `@prism/api-client` regenerated.

### Cycle 2: `prism-cli`
- `prism backup create | verify | restore`: one sealed file holding `pg_dump -Fc`, the master key, artifacts and a manifest. Sealed with Argon2id (passphrase) and PrismCrypt v1. Restore needs an empty data dir and refuses a non-empty database.
- `prism keys export | import | show`: master-key escrow in the same sealed format, with a fingerprint to compare.
- `prism db inspect`, `prism scan --offline` (walks a folder and prints what the scanner would identify, without a worker).
- `prism status | jobs | rescan` against a running worker's API.
- Round trip: back up a worker holding an encrypted MinIO file, restore into a new data dir, sign in and decrypt the file bit-exact.

### Cycle 3: Prometheus `/metrics`
- Off by default. Admin → Settings → Integrations → Prometheus metrics turns it on and shows a scrape token once; scrapes need `Authorization: Bearer <token>` (401 otherwise, 404 while off).
- HTTP request counts by route template and a latency histogram, bytes served by kind and relay, jobs by type and result, queue depth, live transcodes, Watch Party rooms, DB pool, library storage and build info.
- `docs/SERVER_ADMIN.md` has a sample Prometheus scrape config.

### Cycle 4: Comics (CBZ / CBR / CB7)
- The scanner sniffs magic bytes (a `.cbr` that is really a zip still opens), sorts pages naturally, reads `ComicInfo.xml` (series, number, writer, manga direction, cover page) and takes the cover and page count.
- RAR through the `unrar` crate (the UnRAR license allows extraction only; noted in `docs/SERVER_ADMIN.md`), 7z through `sevenz-rust2`.
- Reader: single page or two-page spread, fit width or height, zoom, right-to-left, keyboard and swipe, preloading of nearby pages, progress synced like other books.
- CBZ on encrypted S3 is read in the browser with ranged reads of the central directory and each page (0 worker bytes). CBR and CB7 pages come from the worker (documented exception).

### Cycle 5: Offline auto-sync rules
- Rules per device: next episodes, audiobooks in progress, a playlist, latest podcast episodes, a bookshelf; each with a count, an order and an on/off switch, and a storage budget for the device.
- `GET /api/v1/offline/plan?device_id=` returns what the device should hold, in priority order, cut to the budget and filtered by the active profile's limits.
- `@prism/player` `reconcile()` diffs the plan with the device's vault (removals first, then downloads), against a vault adapter; the desktop vault is the first adapter.

### Cycle 6: Casting
- AirPlay through `webkitShowPlaybackTargetPicker` (Safari and the Tauri WebView with `allowsAirPlayForMediaPlayback`).
- Chromecast through the Cast Web Sender SDK and the Default Media Receiver.
- Receivers can't send a bearer token or decrypt PrismCrypt, so a cast plays a signed, short-lived, single-file worker URL. Links expire, are scoped to one file and die with the session that made them.

### Cycle 7: TV sign-in and the 10-foot layout
- Device-code sign-in: `POST /api/v1/auth/device/start`, `POST /api/v1/auth/device/token` (poll), and a Link a device page in Settings that also opens from the QR code. Codes expire after 10 minutes; starts and polls are rate limited.
- `?tv=1` (or the Android TV build) switches the web app to the TV layout with D-pad spatial navigation.
- Android TV: `LEANBACK_LAUNCHER`, a banner, leanback and touchscreen declared optional.

### Cycle 8: Apple TV app (`apps/tv-apple`)
- SwiftUI: device-code sign-in, Home rows, detail pages, AVPlayer playback with progress heartbeats and Skip Intro / Skip Credits.
- Encrypted S3 plays direct through `PrismNativeCore`'s loopback decryptor (tvOS added to the package).

### Cycle 9: libmpv desktop engine
- A `PlayerEngine` abstraction in the web player; Settings → Playback offers HTML5 or mpv on desktop.
- The Tauri side loads libmpv at runtime; if loading fails, the player says why and stays on HTML5.

### Cycle 10: Car
- `GET /api/v1/car/browse?node=` serves a small Listen tree (continue, playlists, albums, audiobooks, podcasts) that respects the active profile.
- Android Auto: a Media3 `MediaLibraryService` and `automotive_app_desc.xml`. CarPlay: audio templates in the iOS app.

### Cycle 11: Acceptance suite, docs and screenshots
- `tests/e2e/run_phase4_acceptance.sh` runs Phase 3's suite and every Phase 4 check, then the disk and cleanup audit.

---

## 4. Deferred to Part B (after hardware testing)
- Real Apple TV, Android TV, Chromecast, AirPlay and car head-unit testing.
- A custom Cast receiver that decrypts PrismCrypt on the device, so casting from encrypted S3 needs no worker bytes.
- Background offline sync on phones (BGTaskScheduler, WorkManager) with real network conditions.

---

## 5. Part A Completion Checklist
- [x] **Cycle 1:** PHASE_4.md, migration 0010, Phase 4 DTOs, OpenAPI/TS regenerated.
- [x] **Cycle 2:** `prism-cli` backup / restore / keys / inspect / offline scan / API commands; MinIO round trip.
- [x] **Cycle 3:** `/metrics` with admin toggle, scrape token and sample config.
- [ ] **Cycle 4:** CBZ / CBR / CB7 scanning and reader; CBZ direct from encrypted S3.
- [ ] **Cycle 5:** Offline plan endpoint, reconcile module and rules UI.
- [ ] **Cycle 6:** Signed cast links, AirPlay and Chromecast.
- [ ] **Cycle 7:** Device-code sign-in, TV layout and Android TV build.
- [ ] **Cycle 8:** Apple TV app builds and runs in the tvOS Simulator.
- [ ] **Cycle 9:** libmpv engine with HTML5 fallback.
- [ ] **Cycle 10:** Car browse API, Android Auto service and CarPlay templates.
- [ ] **Cycle 11:** `run_phase4_acceptance.sh` green, docs and screenshots.
