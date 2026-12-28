# Phase 7: finish and verify the roadmap

Start: `a431607`. [Plan](./PLAN.md) and Phases [1](./PHASE_1.md), [2](./PHASE_2.md),
[3](./PHASE_3.md), [4](./PHASE_4.md), [5](./PHASE_5.md) and [6](./PHASE_6.md) remain the
scope. Earlier passes are evidence for those builds only. **Verified** applies to the named
flow, **partial** means work or proof remains, **unbuilt** means the feature is missing and
**blocked** identifies a specific dependency. See Git history for delivery.

| Flow | Implementation and evidence | Remaining work and next test |
|---|---|---|
| HLS access | Verified for direct WebKit and linked relay conversions. Cycles 1 and 53 bound segments and stop to the opening account and profile. Cycle 144 verified relay access, refresh, reconnect and revocation with FFmpeg and WebKit. Phase 7 includes the full MinIO launch and renewal suite. Cycles 145 and 149 verified fallback in Watch, including a lost reply with one conversion slot. Cycle 155 verified one HLS retry on a linked Chromium restart. Cycle 202 verified paused recovery and adaptive quality changes during conversion in macOS WebKit. Cycle 212 verified subsecond adaptive clips in Chromium and WebKit. Cycle 243 answered playlist requests held at shutdown with a retry instead of an error. Cycle 284 buffered short adaptive segments and preserved the final audio packet across a late playlist reload. Cycle 285 recovered a native WebKit start that froze with a full buffer. | Test physical receivers. |
| Playback choice and quality | Partial: `prism-transcode` selects direct, remux, audio or video. Cycles 13–15 verified segment sync and limits, 31–33 audio selection and retry, 36–38 VP9/Opus recovery, 50–52 adaptive switches and seeks beyond generated video and audio. Cycles 54 and 56 verified native WebKit and mpv file time and progress. Cycles 59–61 and 67 verified subtitle timing, selection, fallback, short and uncached mpv seeks. Cycle 78 verified per-device stereo mixing on Watch and Listen. Cycles 80, 82 and 87 recovered missing picture or sound, over-limit copied video and direct VP9 decoder failures. Cycles 88–89 verified HDR10 and HLG conversion on full encodes and by device request. Cycle 113 verified retry on a growing playlist at a nonzero offset. Cycle 143 verified missing channel counts with and without a known layout. Cycle 157 verified series soundtrack preferences across Up Next, mpv and a second browser. Cycle 158 verified subtitle language and Off across Up Next, browser and mpv. Cycle 159 verified direct mpv playback with an alternate soundtrack and embedded captions. Cycles 160 and 263 verified embedded PGS subtitles and paused track changes in a macOS window. Cycle 196 verified the Apple TV client's resume, skip and progress with macOS AVPlayer. Cycles 222 and 223 kept films, conversions, music, mpv and the Apple TV player running past the access token's lifetime. Cycle 226 resumed a cleared conversion in the Apple TV player. Cycle 230 finished long titles at their end. Cycle 231 gave the Apple TV player the same recovery as the others. Cycle 288 resumed a remux before the worker finished it. Cycle 240 reconnected browser, mpv and native players that lost their stream. Cycle 242 showed captions stored inside video files. Cycle 243 kept a new conversion from running dry. Cycle 246 converted songs and books the browser can't decode. Cycle 255 let each device choose a streaming quality. Cycle 258 kept old mpv positions and end events out of the next file. | Test physical TV timing, codec/profile, native surround output, and physical HDR output. |
| Encoder and session lifetime | Partial: Cycles 2, 20 and 68–74 covered startup, capacity, idle cleanup, damage, stalls and worker death. Cycles 75–77 verified VideoToolbox, explicit hardware choices, software recovery and dashboard reporting. Cycle 79 caught clean EOF inside declared MP4 media on disk and S3. Cycles 81–84 verified post-start failure reporting, capped segment cleanup, hls.js quality changes and Watch retry in Chromium and native WebKit HLS. Cycle 181 verified tool discovery, recovery and automatic VideoToolbox on local disk and MinIO. Cycle 213 verified startup and active conversion on a full disposable macOS volume. Cycle 215 verified capped adaptive VideoToolbox on disk and MinIO, with software recovery on oversized output. Cycle 225 resumed conversions cleared during a long pause or lost to a worker restart in hls.js, native WebKit and mpv. Cycles 243, 284 and 292 verified paced starts and faster opening playlist updates. | Verify automatic selection and real NVENC, QSV, VAAPI and AMF output on Linux and Windows. Check signed packages, other input damage, rates on the remaining hardware, HDR and errors on mpv, TV and physical devices. |
| Remote media | Partial: Cycle 4 verified bounded raw and encrypted S3 inputs for HLS and Cast. Cycle 19 verified Cast and sender expiry. Cycles 34 and 44 tested encrypted Watch and Listen ranges, renewal, cancellation, CORS fallback and revocation. Cycle 45 checked receiver key lifetime and large-file fallback in Chromium. Cycles 47–48 verified Next, pause, outage recovery and denial during raw S3 renewal. Cycles 62–63 verified mpv track selection and recovery, browser subtitles and early S3 refusals in Watch and Listen. Cycles 124, 127 and 135 verified encrypted and raw S3 renewal in both native car clients. Cycle 146 measured encrypted Listen through the relay with one renewal and zero proxied media bytes. Cycle 147 verified revoked relay renewal and fresh access in Watch and Listen. Cycle 150 verified large authenticated relay file reads and cancellation. Cycle 151 verified linked Watch, Listen, EPUB, PDF and CBZ file reads. Cycles 152–154 verified in-app artwork, card tint and browser and mpv subtitles after relay fallback. Cycle 155 verified relay playback after app reload and token rotation. Cycle 161 measured peak worker memory during competing raw and encrypted MinIO seeks. Cycles 162–163 verified recovery during silent encrypted and raw S3 opens. Cycle 194 verified bounded recovery of interrupted encrypted reads after opening. Cycle 235 opened encrypted files from a worker at a plain HTTP address. Cycle 245 cast queues, series and long evenings against a stand-in receiver. Cycles 271–272 bounded encrypted ranges on phones and desktop, including open-ended desktop seeks. | Check OS media artwork and recovery on receivers. |
| Configuration | Partial: Cycle 20 verified conversion slots and segment length. Cycles 70–73 covered scratch location, idle cleanup and replay eviction. Cycle 76 verified Admin encoder selection, upgrades, restart and reset during encoding. Cycle 85 verified a per-conversion output limit and retry. Cycle 161 measured aggregate scratch during scans and checked the two-slot limit. Cycle 193 verified TMDB key rotation during searches, removal, restart and redacted failures. Cycles 78, 144, 170–172, 239 and 255 covered stereo, relay reconnects, offline rules, automatic scans and device bandwidth. Cycle 282 verified AcoustID key rotation and saved relay settings across restarts. | Test phone network and charging policies under load. |
| Server operation | Partial: worker, tray, relay, CLI and Postgres tests in Phases 1 and 4. Cycle 8 verified isolated managed Postgres shutdown and restart. Cycle 146 verified interruption and restart of loudness analysis. Cycle 156 verified shutdown and recovery during blocked catalog and cover requests. Cycle 166 verified sealed backup restore, rollback, escrow and decrypted MinIO bytes on managed and external PostgreSQL. Cycle 182 verified port conflicts and retry with both PostgreSQL modes. Cycle 185 verified interrupted first boot and retry on managed PostgreSQL. Cycle 188 verified close during playback, restart, quit and the macOS login plist in a temporary home. Cycle 189 verified a populated Phase 5 upgrade and restart in both PostgreSQL modes. Cycle 201 isolated managed database port collisions during startup. Cycle 221 stopped the worker promptly during probes and preview generation. Cycle 228 let the managed database start on a busy or recovering host. Cycle 232 ended every media tool with the worker, even after a crash. Cycle 244 kept a Mac awake while someone plays or imports. Cycle 247 stopped a cancelled request from swallowing later database writes. Cycle 256 verified startup with only PostgreSQL 18 visible. | Exercise packaged login on hardware. |
| Library safety and ingestion | Partial: immediate Pending playback and concurrent attachment verified in Cycle 3. Upload authorization, shared-source isolation and member destination selection verified in Cycles 6–7. Duplicate names, encrypted rescans, local resume, S3 multipart retry and expiry verified in Cycles 9–12. Cycle 23 tested detachment and reattachment during playback. Cycles 90–91 verified listing failures, empty mounts, failed local and S3 reads, decryption errors and recovery. Cycles 100, 102 and 103 verified late attachment, interrupted replacement scans and refreshed video details across overlapping local folders and S3 prefixes. Cycles 104–107 recovered interrupted publication, unfinished filing, lost completion replies and dropped chunks. Cycles 108–111 bounded browser uploads and verified retry, cancellation, profile isolation and admin recovery during removal. Cycle 192 verified mixed relay imports, interrupted replies and rescans on disk and encrypted MinIO. Cycle 200 verified cleanup of decrypted analysis files after a crash. Cycle 208 verified folder selection, duplicate names and encrypted audiobook and podcast playback after restart. Cycle 209 verified mixed file and folder drops in Chromium. Cycles 233 and 266 opened books from slow storage and kept reading across seven-second S3 stalls. Cycle 234 finished imports after an outage. Cycle 239 found new files automatically. Cycle 241 followed renamed files and hid deleted ones. Cycle 253 let the phone apps finish uploads on their own. Cycle 287 delivered iOS upload refusals while the sender was still writing. Cycle 292 verified playback during 24 scans of a shared folder. | Test native drops, folder pickers and phone uploads in the background on a device. |
| Account and profile isolation | Partial: Phase 6 tested private events, progress, link rotation and launch state. Cycles 16–18 verified Cast profile changes, concurrent refresh and sign-out, profile deletion, companion sessions and TV codes. Cycles 21–26 covered live grant, attachment, playlist sharing and profile changes during playback, offline planning and download. Cycle 35 removed persistent file keys. Cycle 39 protected preview frames and timelines. Cycles 130–133 stopped stale phone sync, delayed car links and cross-login refresh, retries and cached views. Cycle 134 verified profile switches during offline progress replay. Cycle 136 verified live Watch Together revocation and profile isolation. Cycle 148 stopped a lost reply from replaying a playlist write or rotating refresh through the relay. Cycle 164 isolated search text, scope and results across profiles. Cycle 167 verified a two-tab profile change during room reconnect. Cycle 168 verified private notes, exports and profile deletion. Cycle 169 filtered series by rating. Cycle 170 verified private shelves and device rules. Cycle 171 hid restricted titles and IDs in skipped downloads. Cycle 172 separated device previews from sync and stopped delayed work after profile changes. Cycle 173 protected desktop downloads against inconsistent plans. Cycle 174 verified desktop repairs and shared copies. Cycle 175 verified streamed desktop downloads and cleanup on failure. Cycles 190–191 verified forced exit and sign-out during desktop downloads. Cycle 227 kept several tabs of one login signed in through token refreshes. Cycle 252 added several servers. Cycle 261 kept saved logins private after a restricted sign-out. Cycle 274 retired local decryption URLs on close. Cycle 276 kept simultaneous iOS requests on one local server. | Check background cancellation and sign-out on phones. |
| Identification | Partial: Cycle 91 verified plaintext hashes on encrypted S3. Cycles 92–99 covered comics, generic names and tags, book credits, guessed albums and movie folders. Cycles 118–121 verified book searches, explicit release years, music review, AcoustID tags and repeat scans of release samples. Both modes identify all 25 ebooks and 54 tracks correctly. Cycle 186 kept three concurrent cuts together with subtitles and extras. | Four keyless films still lack years. Use corroborated metadata only. Repeat both modes after identification changes. |
| Watch, Listen and Read | Partial: web suites in Phases 1–6. Cycles 27–28 verified available song copies and profile-scoped playlist previews and edits. Cycles 29 and 136–140 checked Watch Together stalls, access, reconnects, browser media keys, durable room changes and exit retries. Cycle 30 checked history and stats after profile and access changes. Cycle 42 verified full-length local seek previews. Cycle 64 tested skip markers in mpv and HTML5, including live edits. Cycle 92 verified local and encrypted comic reading and cross-client page sync. Cycle 101 verified Listen shelf membership during scans. Cycle 141 verified handoff between Listen and Watch, including delayed loads and commands. Cycle 165 verified fresh playback from search and paused music on relaunch. Cycle 168 verified two readers on a shared EPUB and separate Markdown downloads. Cycle 176 opened older ebooks and resumed audiobooks from Next. Cycles 177–178 verified revision checks, offline EPUB replay, conflicts, profile changes, revocation and Markdown export. Cycle 204 verified separate resume lists for audiobooks and podcasts. Cycle 205 verified PDF scroll, offline notes and bookmarks between browsers. Cycle 206 verified PDF retry and cancellation on raw and encrypted MinIO. Cycle 207 verified offline audio bookmarks in a second browser after worker restart. Cycle 210 verified PDF width, page and spread fitting on resize. Cycle 211 verified PDF outline and thumbnail jumps on local, raw and encrypted storage. Cycle 217 verified mixed fixed and reflowable EPUB pages in both layouts. Cycle 218 verified cross-client EPUB text positions and offline scroll replay in both browser engines. Cycle 220 kept EPUB, PDF and comic readers in place across token refreshes and cancelled abandoned downloads. Cycle 224 recovered lost comic pages in place and failed or silent book downloads. Cycle 229 searched by artist, author, narrator and show. Cycle 236 reached every title in a large library. Cycle 237 kept a viewer's place in a show. Cycle 238 read large PDFs in the installed apps. Cycle 248 played and read downloads without the worker. Cycle 250 played albums without pauses. Cycle 251 downloaded a show's next episodes instead of its specials. Cycle 254 continued video podcasts in Watch. Cycle 259 verified offline CBR and CB7 downloads and a CBR restart in both browser engines. Cycle 283 covered both import flows, restart and a second browser for movies, TV, video podcasts, songs, PDFs and CBZ. See Cycles 207–208 and 217 for spoken audio and EPUB. | Verify offline replay and file selection on physical devices. |
| Device picker and transfer | Verified: Cycle 112 lists live players for the current account and profile. Cycle 115 verified remote transport, redelivery and expiry. Cycle 116 verified fresh destination authorization, paused queue and track continuity, readiness gating, exact position preservation, denied-destination recovery and source withdrawal with two live clients. Cycle 216 verified retry during a stalled refresh and timeout before readiness. | Test native clients and physical-device handoff separately; keep the web flow in integrated acceptance. |
| Native and Part B | Partial: see Phases 3–5 §4. Cycles 40–41 and 43 covered simulated receivers. Cycles 55–59 verified real libmpv decode, tracks, seeks, recovery, replay, sidecars and macOS pixels with timed ASS subtitles. Cycles 122–125 and 127 verified CarPlay's AVPlayer engine on macOS and Android Auto's Media3 engine under Robolectric with HLS, local MP3, encrypted MinIO, renewal and synced files. Cycles 126, 128 and 130 verified first sync, repairs, removal and session loss against MinIO. Cycle 132 tested delayed companion linking with a bridge double. Cycle 135 checked raw MinIO ranges and revoked renewal on both clients. Cycle 142 verified desktop command routing using bridge doubles and real headless mpv. Cycle 183 verified the car engines again with local and MinIO audio. Cycle 214 verified macOS video windows and controls without shell library paths. Cycle 244 checked the Mac's sleep assertions with real libmpv. Cycle 267 added opt-in biometric PIN entry and verified fallback with two workers and a phone bridge double. Cycle 269 connected the phone lock screen to Watch and verified room control permissions with a Capacitor double. Cycles 279 and 281 verified Cast handoff, Stop and rewind with a simulated TV. Standalone AVPlayer and Media3 room sync remains unbuilt. | Test physical media keys, native room drift under 300 ms, PIN prompts, background transfers, packaged mpv controls and sound, TVs, Cast, AirPlay and closed-app car playback on hardware. |
| Usability and performance | Partial: Phase 6 captured setup and player screens. Cycles 65–66 verified mpv menu contrast and separate HTML5 skip and seek targets at 390/820/1280/1920 px. Cycles 86, 161 and 179 measured catalog latency on 21,200 items. Cycle 179 compared four playback paths through 36 rescans with no stalls. Cycle 219 measured HLS buffering separately from seeks. Cycle 180 reduced Watch, Listen and Read home latency and restored episode numbers. Cycle 292 covered longer playback under scans. | Check touch, focus and reduced motion on physical devices. |
| Integrated acceptance | Verified on `9fe5fec` in 2 h 19 min. All 52 Phase 7.5 invocations and 12 cleanup audits passed with no tracebacks. [Results](#cycle-294-integrated-verification) | If upload creation returns 500 again, capture the worker error code and the storage service response code. |
| CI | [Both jobs passed on `9fe5fec`](https://github.com/ArcaneArts/Prism/actions/runs/52311347832). Self-hosted Linux passed 487 tests. The three opt-in cases skipped there passed in the local chain. | Linux CI does not exercise desktop playback or the other hardware encoders. |

## Repeating the checks

Run `bash tests/e2e/run_phase7_acceptance.sh` without flags in a clean checkout.
Set `PRISM_TEST_HARDWARE=videotoolbox` on a compatible Mac and point
`PRISM_TEST_LIBMPV_PATH` at libmpv to exercise a real decoder.
Without it the mpv test only checks the loader error. On Xcode 27.3 `strip` damages
Rust macro libraries. Set `CARGO_PROFILE_DEV_STRIP=none` and
`CARGO_PROFILE_DEV_BUILD_OVERRIDE_STRIP=none` there. For a separate parallel run with
`run_suites.py`, build `mpv_bridge` in the desktop crate first.

## Open work

- Standalone AVPlayer and Media3 room sync through the loopback decryptor is unbuilt.
  [Phase 3 §4](./PHASE_3.md#4-deferred-to-part-b-after-real-device-testing) defers it
  until device testing. Check drift under 300 ms through stalls, seeks and reconnects.
- On an iPhone and Android phone, verify biometrics and PIN fallback, lock controls,
  handoff, normalization and gaps between songs. Test OS-woken uploads and offline sync
  on Wi-Fi and cellular, including charging limits, cancellation and sign-out. Check
  playback without the worker (Cycles 248 and 259) and the confirmation before
  removing downloads (Cycle 252).
- Test sign-in and playback on Apple TV and Android TV, then AirPlay and both Cast
  receivers. The custom receiver needs a registered app ID. Closed-app playback needs
  CarPlay authorization and a head unit or simulator, and Android Auto needs a vehicle
  or Desktop Head Unit. See [Phase 4 §4](./PHASE_4.md#4-deferred-to-part-b-after-hardware-testing).
- Check packaged desktop playback on Windows and Linux. Verify real NVENC, QSV, VAAPI
  and AMF output on compatible hosts, including bitrate limits and software fallback.

### Known limits

- A song that is converted, also because of a lower streaming quality, starts after a short
  pause. The streaming quality doesn't apply to casts or the Apple TV app.
- Files renamed on encrypted storage are not followed (Cycle 241).
- Lists on a car screen show up to 100 titles.
- Four films in the benchmark can't be dated without a TMDB key.

## Cycle 1: private HLS sessions

The worker now records successful opens only. It rechecks access on every asset, without
loading all the file's probe data for each segment. The owner can release a stream even if
the title becomes unavailable. Dashboard stop and Cast receivers have separate authorization.

With disposable MinIO and embedded Postgres, 11 tests passed:
`cargo test -p prism-worker-lib --test launch_and_renew_test --test dashboard_test --test playback_and_transcode_test --test profiles_collections_test --test cast_test --test cast_receiver_test`.
`cargo clippy -p prism-worker-lib -p prism-db --tests -- -D warnings` passed.

## Cycle 2: FFmpeg startup, cancellation and cleanup

Before the change a corrupt input left private scratch behind, cancelling an open on a
blocked pipe left a session running, and a video encode past EOF returned a zero-duration
playlist as playable. All three reproductions now pass. FFmpeg writes temporary segments
before publishing them, its diagnostics drain continuously without returning raw stderr,
and the worker stops transcodes before waiting for in-flight requests at shutdown.

`cargo test -p prism-transcode` passed one decision and seven lifecycle tests, including
simultaneous stop and shutdown, a pre-existing directory, duplicate opens and read-driven
idle expiry. FFprobe counted all 10 frames in a one-second remux and FFmpeg decoded it
without errors. The 11 worker tests from Cycle 1 passed again with disposable MinIO and
embedded Postgres. `cargo clippy -p prism-transcode -p prism-worker-lib --all-targets -- -D warnings`
passed. A stream-copy seek past EOF can still replay the preceding keyframe. Test it with
seek and duration handling, separately from the empty full-encode case.

## Cycle 3: immediate Pending playback

The first regression test saw `fresh.mkv` before it had an item. A second reproduced
different item and file IDs for concurrent attachments of the same movie to one library.
Pending now lists playable kinds only with their own library's file link. Unknown files
remain visible. The scanner sends discovery events after linking all attached libraries.
Scan and upload reuse existing links and serialize creation on the source object, without
forbidding intentional multi-episode links.

`cargo test -p prism-db --test db_integration` passed on embedded and Docker Postgres 16.
Three concurrent attempts per kind (video, audio, ebook) returned one pair of IDs per
library, with distinct items in the second library. `pending_sidecars_test` received
HTTP 206 and the exact first 256 bytes of a generated MP3 with background jobs paused.
`playback_and_transcode_test` passed twice with MinIO. It checks the first Pending file,
waits for actual H.264 and AAC probe results instead of a fixed sleep, and confirms remux.
`cargo clippy -p prism-worker-lib -p prism-db --tests -- -D warnings` passed.

## Cycle 4: seekable remote FFmpeg input

Before the change the worker read all 16,868,267 bytes of a 96 s MKV before the first
playlist. Playback and Cast now share a per-job loopback reader. It caps simultaneous
connections at four and reads 512 KiB windows without a plaintext staging file. S3
responses must match the requested range. An encrypted job authenticates one header.

| Bytes read by the worker through first playlist | Raw MinIO | Encrypted MinIO |
|---|---:|---:|
| HLS at start | 2,621,440 | 1,573,312 |
| HLS at 90 s | 1,588,376 | 1,624,374 |
| Cast HLS at start | 1,572,864 | 1,573,312 |

These are samples with 15 ms delay per upstream GET, not fixed read-ahead counts.
`cargo test -p prism-worker-lib --test remote_transcode_test -- --nocapture` with
`PRISM_TEST_MINIO_ENDPOINT` set to disposable MinIO verifies less than half the file at
open, requests no larger than 1 MiB, and no continuing reads after stop. FFmpeg decoded
the first segment fetched over HTTP to the same pixels as the local original in all six
cases. Direct requests fetched 256 bytes from each bucket object with zero bytes at the
worker's storage proxy. This test uses no relay. The Phase 3 web run also observed zero
worker media requests during direct encrypted Watch Together playback.

Build `pnpm --filter @prism/web build` before the Cast receiver tests. Thirteen tests
passed across `storage_integration`, `cast_receiver_test`, `cast_test`, `dashboard_test`,
`launch_and_renew_test`, `playback_and_transcode_test` and `remote_transcode_test`.
`cargo test -p prism-transcode` passed all nine tests, including blocked loopback
cancellation and listener release. `cargo test -p prism-worker-lib --lib transcode_input`
and strict all-target Clippy for the worker library, transcode and storage crates passed.

## Cycle 5: observe completed probes in the metrics test

The unskipped Phase 6 chain passed P4.2, including sealed backup, restore and key escrow.
At P4.3 the second title appeared while its probe was still running. The scrape correctly
reported 1,024 streamed bytes but only one completed probe. `metrics_test` now waits for
the H.264 result and the successful job for each specific object before scraping. It
requires a nonzero baseline and an increase after the second scan. The worker is unchanged.
`cargo test -p prism-worker-lib --test metrics_test` passed three consecutive runs, as did
`cargo clippy -p prism-worker-lib --test metrics_test -- -D warnings` on a single run.

## Cycle 6: bind uploads to writable library sources

Before the fix, three invalid destinations returned 201, HEAD still returned 204 after
revocation and a shared upload returned two libraries' item IDs. These requests now return
403 or, for a successful upload, only the selected library's IDs. Manual matches stay in
that library. A shared video still gets a codec probe and an uploaded sidecar still attaches
to its video. The worker limits a new part signature to the remaining session lifetime or
one hour, whichever is shorter. Revoking access prevents new signatures and completion,
not use of an already signed URL before its expiry.

`cargo test -p prism-worker-lib --test upload_access_test -- --test-threads=1` passed all
five cases with managed Postgres and disposable MinIO, including a signed part PUT, a
revoked grant, an admin subprofile, an expired session and an H.264 video in two libraries.
The playback, Cast receiver, remote transcode, launch, comics, sidecar, events, loudness,
Listen/Read, S3 ingest and identification/import integration suites passed with MinIO.
The CLI backup/restore round trip, event routing unit test and strict all-target Clippy
for the worker library, database and CLI passed too.

**Acceptance after Cycle 5.** The Phase 4 rerun passed Android JVM and debug builds,
iOS build and Swift tests, and tvOS build and live worker tests. TVOS.4 XCUITest could not
resolve Apple TV 4K (3rd generation) (at 1080p): CoreSimulator 1171.7.0 was installed,
1215.3.0 required. Align Xcode and CoreSimulator, then rerun the unskipped chain and
confirm the simulator smoke test passes. `python3 -u tests/e2e/run_phase4_web_e2e.py`
passed independently (one comic range GET, zero worker media requests). Mocked libmpv
and HTML5 fallback are not native decode evidence. Phase 5 passed workspace Clippy but
`initdb` ran out of shared memory IDs during concurrent worker suites. Run these serially.

## Cycle 7: let members upload without admin access

Import used to call the admin sources and activity endpoints, get repeated 403s and leave
members with an empty picker. The new targets endpoint shares the worker's authorization
query. The picker shows only allowed destinations and never redirects queued files when a
grant disappears. A failed lookup offers a retry, distinct from having no writable library.

Run `pnpm --filter @prism/web build`, `cargo build --bin prism-worker` and
`python3 -u tests/e2e/run_phase7_web_e2e.py`. Headless Chromium recovered from a 503,
selected defaults across libraries sharing a source, retained the queue through revocation
and restored access, then uploaded a byte-identical MP4 to the selected folder. Zero admin
requests. Inspected the queue at 390, 820, 1280 and 1920 px in both themes with reduced
motion (`PRISM_P7_SHOTS` sets the output directory). `pnpm typecheck`, `pnpm test` and
all five `upload_access_test` cases with MinIO passed, including the encrypted source
response and subprofile denial. `pnpm generate:api` reproduced both generated files.

## Cycle 8: stop only the worker's own PostgreSQL process

Serial Phase 5 acceptance still exhausted shared memory IDs in `cast_test`. Removing a
temporary cluster before shutdown made `pg_ctl stop -D` fail. Killing the child then left a
56-byte segment allocated on macOS. The opposite failure was worse: a rejected second
start stopped the first worker's healthy database (SQLSTATE `57P01`). PostgreSQL now
manages its own lock file. Prism sends fast shutdown to its live child by PID, waits for
exit and escalates only on failure or timeout. Seven tests now shut down the worker before
removing the cluster.

`RUST_TEST_THREADS=1 cargo test -p prism-db -p prism-cli` passed. `embedded_lifecycle_test`
checked an existing connection and persisted data after a rejected start and restart, a
moved cluster and the actual macOS shared memory ID after directory removal. Car, Cast,
episode names, Listen metadata, profile state, review tools and strict all-target Clippy
for `prism-db` and `prism-worker-lib` passed. The set of allocated IDs was unchanged.
`cargo test -p prism-worker-lib --test perf_probe_test -- --ignored --nocapture` seeded
21,200 items in 1.2 s. Debug home p50/p95 over 25 requests: Watch 62.8/79.9 ms, Listen
102.4/128.0 ms, Read 28.6/33.6 ms. This is a baseline, not a speedup claim.

**Independent acceptance at `4791678`.** `PRISM_SKIP_PHASE4=1 RUST_TEST_THREADS=1 bash
tests/e2e/run_phase6_acceptance.sh` skipped Phases 1–4. Phase 5 passed workspace Clippy
and tests, MinIO, client tests and builds, Info.plist checks, Playwright and cleanup.
The receiver read twice from MinIO with zero worker media bytes. Offline sync resumed at
131,072 bytes and decrypted both tracks to their originals. These are browser tests, not
evidence from a physical TV, car or phone.

The same run passed P6.1–6 and the cleanup audit. The second browser reflected progress
in 0.1 s. Playback reached 26.2 s on a 20 s link after one renewal. The 364-file benchmark
reproduced both baselines (correct / incomplete / pending / wrong / missing): TMDB
325 / 1 / 7 / 31 / 0, keyless 319 / 5 / 7 / 33 / 0. Each mode took 7 s. Phases 1–4 were
not run in this pass, regardless of the script's final banner.

## Cycle 9: keep both uploads and their keys

Before the fix a second writer replaced the first file locally and on MinIO. Two encrypted
uploads named `film.mp4` left only one catalog row, with the wrong key for its storage path.
The worker now reserves a distinct logical path for each open session. Publication creates
the object and key in one database transaction. The filesystem and S3 reject late collisions
even across overlapping sources. A scan uses the keyed object's logical path and plaintext
length instead of filing a second copy under its ciphertext name.

With disposable MinIO and managed Postgres, `cargo test -p prism-storage` and
`cargo test -p prism-worker-lib --test upload_access_test -- --test-threads=1` cover racing
writers, redirected staging files, reverse completion, cancellation after a 409 and two
rescans in each encrypted filename mode. Both copies decrypted to the uploaded bytes.
`python3 -u tests/e2e/run_phase7_web_e2e.py` checked the saved name in Import and compared
both MP4s on disk. Web typecheck, 77 web tests, the production build and strict all-target
Clippy for storage, database and worker library passed.

## Cycle 10: resume local uploads at the committed offset

The old worker accepted a stale offset, overwrote `good` with `bad!` and published four
of eight declared bytes. It also rejected the browser's first 5 MiB chunk with 413.
Only the upload route now accepts up to 16 MiB. Each write reserves the current offset
in Postgres, syncs the file and commits progress before acknowledging. After an interruption,
retrying replaces any unacknowledged tail. Completion checks the staged size and optional
BLAKE3 before publication. Cancellation and completion cannot both win.

All three new `upload_access_test` cases failed on `e3a01a9`. All ten passed with MinIO
after the fix. Restart preserved offset 5,242,880. Of two different tails sent concurrently,
one got 204 and the other 409. Only the winner's bytes were published. The live HTTP
reproduction now returns 409 for stale offsets and premature completion, with no file
published. `python3 -u tests/e2e/run_phase7_web_e2e.py` verified two browser PATCH requests
at offsets 0 and 5,242,880 and compared the whole MP4 on disk.

## Cycle 11: verify S3 parts before publishing

On `ef7ee83` the worker returned 201 and created an item after receiving only the first
5 MiB of an encrypted two-part upload. It also signed part zero. The worker now checks
each part's number, stored length and ETag against S3's paginated `ListParts` response.
The first signed URL or accepted `PATCH` reserves that transfer method so a signed PUT
cannot replace a chunk acknowledged by the worker.

With disposable MinIO, `cargo test -p prism-worker-lib --test multipart_upload_test`
verified 409 for partial uploads, an oversized tail, stale, missing and duplicate receipts
and mixed transfer methods. No object or catalog row appeared. After a worker restart
the client repaired the tail, submitted receipts in reverse order and read back all
5,243,392 plaintext bytes. The raw proxy case compared both chunks and a separate direct
upload stored an empty object. `cargo test -p prism-worker-lib --lib routes::uploads`
checks the 10,000-part boundary without allocating a large file. `s3_ingest_test` caught
a compatibility issue with the 40 MB single-PUT fixture. A single part with the exact
stored length and matching receipt now works too. Storage conformance, 17 worker
integration cases, the encrypted CLI backup/restore and strict Clippy passed.

## Cycle 12: reclaim abandoned uploads

On `f290e73` an expired partial file survived restart and S3 cancellation returned 204
even for a missing bucket. The worker now queues expired open sessions on startup and
every minute. Cleanup checks expiry again when it locks the session. Both manual and
automatic cancellation commit only after removing the staged file or aborting the
multipart upload. Repeating cancellation after the parts are gone succeeds.

`RUST_TEST_THREADS=1 cargo test --locked -p prism-worker-lib --test upload_cleanup_test`
with disposable MinIO and managed Postgres passed three cases. Restart removed one local
partial and one S3 upload, leaving the original, another UUID's partial and a live session
untouched. A missing bucket returned 500 and cancellation worked after reconnection.
With staging offline, the same job retried three times, then stopped. The test advanced
each retry deadline, restored staging and retried through the admin API. A session whose
expiry changed while queued kept its file. The same run passed 14 other worker cases,
five storage tests, `prism-cli`'s sealed backup round trip and strict all-target Clippy
for the worker library, storage and database crates.

## Cycle 13: cut full-video HLS on keyframes

On `4c90f3b`, `cargo test --locked -p prism-transcode --test encoding -- --nocapture`
produced three segments of 10.417, 10.417 and 3.167 seconds for a 24 s, 24 fps clip.
The muxer waited for the next keyframe. The H.264 encoder now starts a closed GOP at
each four-second target. The same clip produced six four-second segments. Starting
6.25 s into the 24000/1001 fps fixture produced four 4.004 s segments and a 1.752 s tail.

FFmpeg and ffprobe 8.1.2 decoded each segment with its init file and both whole playlists.
Decode timestamps increased, adjacent video boundaries differed by less than 2 ms and
audio and video starts and ends agreed within 50 ms at both 48 and 44.1 kHz. All ten
transcode tests, 12 worker cases including Cast and remote seeking, and strict all-target
Clippy for both crates passed. This covers one rendition. Stream copy still uses the
source keyframes. Total bitrate enforcement remains open.

## Cycle 14: budget video, audio and packaging together

`cargo test --locked -p prism-transcode --test encoding -- --nocapture` measures actual
media segment bytes, including fMP4 overhead but excluding the playlist, init file and
network headers. It decodes the result. The video input uses the ultrafast H.264 preset.
The audio-only case uses 16 seconds of seeded stereo noise in FLAC. Measurements in bps:

| Cap and fixture | Average at `8fe281c` | New average | Highest full segment |
|---|---:|---:|---:|
| 300,000 video, 24 fps | 607,253 | 242,381 | 252,810 |
| 300,000 video, fractional fps after seek | not measured | 238,996 | 256,482 |
| 64,000 video, 24 fps | not measured | 53,301 | 55,256 |
| 64,000 audio only | 193,963 | 57,006 | 57,134 |

The worker and Cast now use the same plan as FFmpeg. A substituted 48,000-byte audio
segment previously passed through at a 64 kbps cap. The manager now rejects the actual
oversized segment before serving it. `profiles_collections_test -- --nocapture` on a
live worker previously got the 2 Mbps original with a client limit of zero. It now gets
400 for 0, -1 and 63,999. The 500 kbps kids profile delivered 378,930 bps with no device
cap, 239,000 at 300 kbps and 373,648 at 800 kbps. The low-rate original still plays direct.
All 12 transcode tests and 12 worker integration cases with MinIO and managed Postgres
passed, as did strict all-target Clippy for both crates. A separate 12 s FFmpeg stress
run with noisy 720p60 input decoded successfully. The highest four-second segments were
59,402 and 260,786 bps at the respective 64 and 300 kbps limits.

## Cycle 15: enforce current limits on existing links

On `c1f5b17` a 500 kbps profile could fetch the 2 Mbps original with a range request
(`206`). Tightening limits left an existing HLS playlist, encrypted S3 renewal and Cast
direct credentials available (`200`). The worker now refuses these requests with `403`
or `401` for receivers. Tests also cover init files, fragments, HEAD, passing a movie to
the subtitle route, switching back to a looser limit and stopping an old session. PDFs,
comics, subtitles and low-rate originals still work. Previously signed URLs remain usable
until expiry. A new Cast session delivered 101,820 bps at 128 kbps and 53,254 at 64 kbps
on a four-second encrypted MinIO clip. These are HTTP receiver tests, not device tests.

Reproduce with `cargo test --locked -p prism-worker-lib --test profiles_collections_test
--test launch_and_renew_test --test cast_receiver_test --test cast_test -- --nocapture`
with disposable MinIO and managed Postgres. All 18 cases across ten worker suites, 12
`prism-transcode` tests and strict all-target Clippy for both crates passed.

## Cycle 16: end a device's casts when it switches profile

On `6209da0`, after selecting a kids profile the previous viewer's R-rated AirPlay URL
still returned `200`. The kids profile could also revoke another profile's cast (`204`).
`cast_test` now gets `401` and `404` respectively. Switching back leaves the old link dead
and the other sign-in playing. Refresh and same-profile selection preserve the link.

`cast_receiver_test` checks encrypted MinIO credentials, worker streams, HLS and scratch
cleanup. A real PostgreSQL row lock holds a cast at publication while its profile changes.
The old worker returned `201`. Now it returns `401`, with zero links, jobs or scratch files
left. Run `cargo test --locked -p prism-worker-lib --test cast_test --test cast_receiver_test`
with disposable MinIO for all seven cases. These checks exercise HTTP, not a physical receiver.
The wider run passed 15 worker cases and nine database tests, including managed and external
PostgreSQL, and strict all-target Clippy for `prism-worker-lib` and `prism-db`.

## Cycle 17: overlapping requests on one sign-in

On `a75c811`, two refreshes of one token both returned `200`. A refresh racing sign-out
also returned `200`. Switching to Kids missed a newly rotated session, and a stale request
could switch back to main without a password. The worker now locks the original session
before changing the family and checks which profile authorized a switch.

`RUST_TEST_THREADS=1 cargo test --locked -p prism-worker-lib --test users_test racing_`
holds the session row until both HTTP requests are waiting in PostgreSQL. One refresh
succeeds, the replay returns `401` and revokes both tokens. Sign-out in either order
leaves zero live sessions and relay keys for the tablet. Both access tokens inherit Kids
after rotation and a stale switch gets `409`. A separate owner sign-in still works.
The wider run passed 21 worker tests with MinIO, nine database tests across managed and
external PostgreSQL, `pnpm --filter @prism/api-client test` (11 tests) and strict all-target
Clippy for `prism-db` and `prism-worker-lib`.

## Cycle 18: sign out devices when their profile is deleted

On `94f171c`, deleting Kids left a tablet on the owner's main profile. Listing admin
users returned `200` and an approved TV code still issued tokens. Migration `0017`
prevents a deletion from clearing a live session's profile and removes the profile's
TV codes. The worker revokes affected sessions and relay keys in the same transaction.
TV and companion sign-ins start on their assigned profile, never temporarily on main.

`cargo test --locked -p prism-worker-lib --test users_test --test device_auth_test
--test launch_and_renew_test deleting_a_profile` now gets `401` for the tablet, both
rotations including a concurrent refresh, and the car companion. The TV gets `expired`.
The separate owner sign-in works. Deletion stopped both player and Cast HLS with no
remaining jobs, dashboard transcodes or scratch directories. `profile_sign_out_migration_test`
upgraded populated version 16 schemas on managed and external PostgreSQL. All 26 worker
cases with MinIO, ten database tests and strict all-target Clippy for both crates passed.

## Cycle 19: keep direct Cast URLs within the sender's authorization

On `1b559ce` a receiver got a 60-second S3 URL with four seconds left on its link
and a 7,200-second URL with 20 seconds left on the sender's session. The worker now
caps new and existing links at the sender's expiry. Cast, player and renewal requests
use the same S3 signing path and report the exact whole-second expiry in the signature.

With MinIO, `cargo test --locked -p prism-worker-lib --test cast_receiver_test -- --nocapture`
measured 4 and 7,200 seconds for encrypted GETs and 20 seconds for both old and new raw
links. The bytes matched. The worker refused a new URL in the final second (`401`),
then MinIO refused the expired GET (`403`). Early revocation cannot recall a URL already
issued. This tests receiver HTTP requests, not a physical Chromecast. All 15 worker,
five storage and two desktop smoke tests passed, as did strict Clippy for those targets
and `prism-db`.

## Cycle 20: control conversion load and HLS segment length

On `c727037` a 12-second MPEG-4/AAC clip produced three four-second segments despite a
saved two-second target. Cast started a second conversion (`201`) despite a one-job
limit. `cargo test --locked -p prism-worker-lib --test transcode_settings_test -- --nocapture`
now fetches and decodes both audio and video over the player and Cast paths. Each produced
six two-second segments. Reset produced three four-second segments. A live change to six
seconds produced two segments before and after a managed PostgreSQL restart.

Cast returned `429` while the only slot was occupied. Direct play still worked. Raising
capacity admitted a cast with four three-second segments. Lowering it left the original
job running. In `prism-transcode`'s `lifecycle` test, six simultaneous starts reached one
FFmpeg input. The other five were rate limited. Cancellation and failure freed the slot.

`python3 tests/e2e/run_phase7_web_e2e.py` exercised the embedded Admin UI against a live
worker, including load and save errors, retries, keyboard validation, reload, touch cancel
and reset. Inspected the dialog in light and dark at 390, 820, 1280 and 1920 px with
reduced motion. Member and Kids requests to read, save and reset returned `403`.
All 55 focused Rust tests passed with disposable MinIO and both PostgreSQL modes,
including partial settings and preservation of unrelated keys. Strict all-target Clippy
passed for core, protocol, transcode, db and worker-lib. `pnpm typecheck`, `pnpm test`,
`pnpm build` and an unchanged second `pnpm generate:api` passed.

## Cycle 21: withhold playback when the requesting profile changes

On `55dc39c`, deleting Kids while its player opened a clip returned `200` to the player
and left one HLS job, one dashboard entry and one scratch directory. Switching profile
during an encrypted S3 open and signing out during renewal both returned `200` too.
The worker now locks the current sign-in for publication only, after FFmpeg startup
or signing. Player and Cast jobs keep their cancellation guard until publication.

Run `cargo test --locked -p prism-worker-lib --test launch_and_renew_test during_playback_start`
with disposable MinIO. PostgreSQL locks pause the real requests. Deletion returned
`401` with all three counts at zero. The switch returned `403` and sign-out returned
`401`, without a URL, key or renewal timestamp change. A second device on the same
profile could renew. Cancelling the handler after the playlist appeared removed it
before the test released the lock. The transcode lifecycle suite also checks shutdown
between readiness and publication. The wider run passed 56 tests with MinIO and both
PostgreSQL modes. Strict all-target Clippy passed for db, transcode and worker-lib.

## Cycle 22: apply permission changes before releasing playback credentials

On `3b73ed0`, six encrypted MinIO requests returned `200` despite a library revocation,
admin demotion, lower bitrate cap, stricter rating rule, closed cast or detached source.
Lowering the cap while opening player and Cast HLS returned `200` and `201` and left
two jobs, two scratch directories, one cast link and one dashboard entry.

`cargo test --locked -p prism-worker-lib --test launch_and_renew_test during_playback_start`
pauses requests at PostgreSQL reads with disposable MinIO. The six requests now return
`403`, `403`, `403`, `401`, `401` and `404` without credentials. Denied requests do not
publish a session or refresh its activity. Both HLS requests return `403` and all four
counts are zero. The worker takes short row locks after signing or starting FFmpeg,
not during storage or encoder work. Already issued URLs still last until expiry.
Shortening the Cast lifetime to ten minutes during signing also returned `401` without
credentials. Retrying produced a URL within the new deadline. The wider run passed 58
tests with MinIO, managed and external PostgreSQL, and strict all-target Clippy for
db, transcode and worker-lib.

## Cycle 23: honor the current library source list on existing links

At `3296b69`, removing a shared folder from one library left its movie range readable
(`206`), all eight player and Cast assets available (`200`) and both copies in the
offline plan. Migration `0018` adds a view matching each file's source to its own
item's library, without changing the stored catalog. Offline selection ranks only
attached media, so an unlabeled subtitle cannot displace a labeled video version.

`cargo test --locked -p prism-worker-lib --test source_attachment_test` uses a real
H.264/AAC MKV and WebVTT file. The range, player playlist, init, segment and subtitle
now return `404`; the four Cast requests return `401`. The other library still serves
the original bytes and is the only one in the plan. Reattaching and scanning twice
keeps the same two item and movie file IDs, progress and original bytes. The MinIO
tests also check renewal, receiver credentials and fallback after detachment, and
confirm that the prior presigned URL still returns the same ciphertext.

The two scans left exactly two source objects and four file rows. The wider run passed
46 worker tests with MinIO and 11 database tests, including the populated `0017` to
`0018` upgrade on managed and external PostgreSQL (`attached_media_files_migration_test`).
Strict all-target Clippy passed for `prism-db` and `prism-worker-lib`.

## Cycle 24: enforce Download separately from View

At `3073eca`, a member lost Download in one of two libraries sharing an MP3. Both
copies still appeared in manual and smart plans and in the car. A Kids session could
also list the parent's phone by ID. The worker now filters libraries before applying
rule counts, checks new reports against the registered profile and requires an exact
profile match for car Downloads.

`cargo test --locked -p prism-worker-lib --test offline_test --test car_test` checks
that only the other copy remains, even for a writer without Download. Streaming the
first copy still returns `206` with the original 256 bytes. Removing all grants gives
empty plans without leaking titles through skipped entries. Restoring access restores
the plans, not discarded reports. This does not yet reauthorize a download requested
from an old plan. Seven worker integration tests, 52 unit tests and strict all-target
Clippy for `prism-db` and `prism-worker-lib` passed.

## Cycle 25: stop syncing private playlists when sharing ends

At `b9b2244` a new subscription got `404`, but two saved rules still returned the
track, playlist ID and new private name, one manual and one smart. Device responses
and plans now resolve the target under the registered profile. Both rules returned
no files or private details, recovered with read-only collaboration and stopped again
when the owner removed the collaborator. Changing a show's rating hid both enabled
and paused rules on a Kids tablet, including from the parent managing it. Sending
the redacted ID back could not turn the rule into every show in progress.

`RUST_TEST_THREADS=1 cargo test --locked -p prism-worker-lib --lib --test offline_test
--test playlists_loudness_test --test car_test` passed 58 tests. The Phase 4 web
runner with `PRISM_P4_ONLY=offline` verified keyboard removal of an unavailable shelf
without changing the two files from another rule. Reviewed light and dark screenshots
at 390, 820, 1280 and 1920 px. Regenerated the API. Web and worker builds, `pnpm
typecheck`, `pnpm test` and strict all-target Clippy for the DB, protocol and worker
library passed. A previously issued plan still needs a download-time check.

## Cycle 26: check Download again before handing out the file key

At `b3f9c64` a phone could plan an encrypted MP3, lose Download, then get `200` and
the file key because sync requested ordinary playback. Desktop, Swift and Kotlin now
use a separate per-file download request. View still permits playback. Update both
worker and clients. This cannot recall a URL, key or copy already on a device.

With MinIO, `cargo test --locked -p prism-worker-lib --test launch_and_renew_test
offline_download` paused the worker during key lookup. Revoking Download or lowering
the profile bitrate returned `403`. Deleting the device returned `404`. None returned
a URL or key. Restoring access returned the exact original bytes without creating
a playback session or conversion. The tests also denied a different profile, wrong
file and hidden title.

- `PRISM_P4_ONLY=offline python3 tests/e2e/run_phase4_web_e2e.py` used managed Postgres
  and a desktop vault adapter. Revocation after planning caused no vault write or
  playback request. Restoring access allowed sync and pausing the rule removed the book.
- `PRISM_P5_ONLY=offline_sync python3 tests/e2e/run_phase5_web_e2e.py` used external
  Postgres 16. The Swift engine resumed after 131,072 bytes and matched both MinIO
  tracks to their respective originals. Pausing the rule cleared the vault and report.
- 81 Rust tests across the worker and protocol, 233 JS tests, four desktop tests,
  44 Swift tests plus the live case, and 41 Android JVM tests passed. API regeneration
  was stable. Strict Clippy for DB, worker library and protocol, typecheck, web, worker,
  Android debug and generic iOS Simulator builds passed. OS wake remains untested.

## Cycle 27: show the available copy of a song

At `472440d`, detaching the first of two identical MP3s left Listen pointing at
the detached copy. A Kids profile also counted a hidden song on its album, artist
and genre. Lists and smart playlists now prefer a copy the viewer can see on an
attached source, then a present file, then the lowest item ID. Both copies remain
in the catalog. Hidden songs no longer contribute to those counts.

`cargo test --locked -p prism-worker-lib --test duplicate_tracks_test` checked
Listen, search, artist detail, a smart playlist and byte-exact playback through
detachment, reattachment, a missing flag, recovery and a rating change. Both
originals stayed intact. All 74 focused Rust tests passed with MinIO, managed
Postgres and external Postgres 16, as did strict DB and worker library Clippy.

`cargo test --locked -p prism-worker-lib --test perf_probe_test -- --ignored
--nocapture` with 21,200 items and 25 timed requests per route measured debug
p50/p95 in ms: Listen home 181/225 before and 146/186 after, artists 75/97 and
47/60, tracks 140/215 and 68/77. The seed has no fingerprints. These runs check
ordinary browsing, not the cost of a library full of duplicates.

## Cycle 28: share a playlist without exposing hidden entries

At `38e7853`, a collaborator without library access saw a count of three instead
of zero. Kids saw three covers instead of one, including art from a restricted
album. A reorder of just the visible entries failed with 400, while a stale
reorder and deletion of a hidden entry both succeeded.

Listen, the playlist list and detail now agree on counts and duration, including
repeated songs. A visible-only reorder keeps hidden entries in their original
slots. The same stale requests now return 400 and 404. Restoring library access
and switching back to the main profile confirmed the original entries survived.

`cargo test --locked -p prism-worker-lib --test music_shelves_test --test
playlists_loudness_test` covers Kids, collaborators and smart playlists. All 67
focused worker tests passed with disposable MinIO, as did `prism-db` integration
tests on managed and external Postgres 16 and strict DB and worker library Clippy.

The first Phase 3 web run stopped before playlists: the throttled viewer lagged
by 929 ms after the barrier. An isolated rerun passed all checks, including
reorder, sharing, collaborative removal and smart playlist results. Startup
spread was 87 ms on that run. The 73.9 MiB fixture set was removed. The first
failure still needs a deterministic reproduction.

## Cycle 29: recover when a viewer's clock stops

A video can report that it is playing and has data while its clock stands still.
At `df2511b`, holding one of three Chromium clocks for 900 ms reproduced a
960 ms spread. The controller had already spent its one startup correction on
the tick that called `play()`. It now detects a stopped clock during startup or
playback, catches up once when it moves and asks the room to wait after 1.2 s.
A slow catch-up seek no longer triggers another seek. A late rejection of an
old play request no longer blocks the next start.

`pnpm --filter @prism/player test` passed 87 tests, including 18 for room sync.
With a rebuilt web client and worker, `python3 tests/e2e/run_phase3_web_e2e.py`
measured 53 ms on start, 24 ms paused, 30 and 27 ms after seeks and 39 ms after
the 900 ms delay. Both encrypted S3 viewers paused for a longer stall and
restarted within 4 ms of one another after 1,230 ms. The limit stayed at 300 ms
and the worker received no media requests for that movie.

The controlled delay does not establish the cause of the original 929 ms spread.
One repeat also caught both S3 viewers paused at 1,258 ms during startup. A
traced retry passed. Capture room and media events if it recurs. Reconnect and
native playback still need separate proof.

## Cycle 30: count only visible activity

On `be12726`, Kids saw three plays and 14 pages instead of one play and two pages.
With the latest song now rated R, `history?limit=1` returned no song at all.
Removing a library left 11 seconds of listening and the last-play time visible.

History now filters by profile, library and effective rating before applying limits,
ranking tracks and artists or computing totals. Progress and history writes use the
same profile. This changes the Phase 6 account-wide smart rules: a sub-profile can
no longer use play count or last played to infer another viewer's activity. The
main profile still sees all authorized account plays. Admin activity retains the
audit record, and restoring library access returns the original history entry.

Reproduce with `cargo test --locked -p prism-worker-lib --test music_shelves_test
--test playlists_loudness_test --test reading_annotations_test` against disposable
storage. All five tests passed with MinIO. The broader run passed 20 worker tests,
three database unit tests and Clippy for both crates. The database lifecycle suite
passed on managed PostgreSQL 17.9 and external PostgreSQL 16.

`python3 tests/e2e/run_phase3_web_e2e.py` passed against the rebuilt worker. Real
playback appeared in listening history and stats. Reading goals counted three pages
and one book. The profile and admin activity screens passed. All 24 originals kept
their inode, size and modification time. The run cleaned up its 74.0 MiB working set.

## Cycle 31: hear the requested soundtrack

At `5109451` the worker accepted `audio_stream_index: 2` but the first HLS segment
decoded to **440 Hz** (track 1) instead of **880 Hz**. Item detail now exposes the
probed audio streams for each file. Playback and Cast validate the absolute index,
choose delivery from that track's codec and map it explicitly in FFmpeg. A compatible
default can still play directly. An alternate needs HLS, not necessarily a re-encode.

Run `RUST_TEST_THREADS=1 cargo test --locked -p prism-worker-lib --test audio_selection_test`
with the disposable MinIO environment for both cases. The tests decode one second
of each fetched init file plus segment at 48 kHz and check the tone within 2 Hz.

- Local H.264: the automatic remux gave 440 Hz. The requested FLAC and TrueHD tracks
  gave 880 Hz as AAC with an unchanged first video packet. A 160 kbps video conversion
  starting at two seconds also gave 880 Hz. An AAC alternate copied both first packets
  unchanged. Negative, video and absent indices returned `400`.
- Encrypted S3: with the second track marked default, automatic playback stayed direct
  and a forced remux gave 880 Hz. Selecting the first track gave 440 Hz from both the
  signed-in player and the token-only custom Chromecast link.

The two selection tests, 27 related worker tests, 83 media/protocol unit tests and 15
transcode tests passed. Clippy passed for those four crates, `pnpm typecheck` passed
and repeating `pnpm generate:api` produced identical files. These tests check link
output, not receiver hardware. Client switching, HLS timeline continuity, native
playback and per-series preferences still need separate checks.

## Cycle 32: change audio without moving the picture

At `c79dafa` there was no HTML5 audio picker. Switching to copied video at 7.330 s
initially showed the wrong frame and a duration of 25.298 s for a 24 s film. FFmpeg
had started at 6 s. The worker now reports the first copied video timestamp and
keeps the matching audio when converting to AAC. Hls.js uses the original timeline.
Switching versions resets the track. Rewinding before the first keyframe opens a
fresh session on the selected track. Closing also stops late arrivals.

- Build `pnpm --filter @prism/web build` then `cargo build --locked --bin prism-worker`.
  Run `python3 tests/e2e/run_phase7_audio_e2e.py`. Chromium measured **439 → 879 →
  439 Hz**. The paused switch kept the red frame at 7.330 s and 1.25×. Rewinding from
  21.45 s saved 7330 ms, the right fraction and track 2. A touch retry after a `503`
  restored the same picture. Closing during negotiation released the resulting job.
- Reviewed both themes at 390, 820, 1280 and 1920 px with `PRISM_P7_SHOTS` set.
  Fixed a white-on-white selector. Contrast measured 19.2:1 light and 19.1:1 dark.
- `audio_selection_test` checked copied AAC and converted FLAC at 2750 ms against
  a 2000 ms keyframe, with converted audio and video starts within 50 ms. In
  `remote_transcode_test`, a 90 s seek read 1,588,376 raw or 1,624,374 encrypted
  bytes through the first playlist of a 16,868,267-byte movie. Both suites used
  isolated MinIO. All 15 transcode tests passed.
- Phase 3 and 7 web suites and Phase 6 `offline_replay,resume_on_launch,scrubbing`
  passed. These tests don't establish physical receiver, native HLS or mpv behavior.

## Cycle 33: retry interrupted video at the last frame

At `ec3837e`, stopping a real HLS job after a paused seek caused four `404`s in
eight seconds with no Retry button. The player still held the opening position.
`VideoPlayerModal` now remembers the last playable position, version, soundtrack,
speed and pause state. Hls.js stops on `401`, `403`, `404` or `410` without waiting
for its transient retry budget. Retry requests a new session. The header keeps the
last delivery reason, not the stream URL or key. A room creation error no longer
interrupts local video.

Rebuild the embedded worker as in Cycle 32 and run
`python3 -Bu tests/e2e/run_phase7_audio_e2e.py`:

- After a real stop and `404`, touch Retry restored the red frame at 7.330 s,
  not the opening 5.250 s, paused on track 2 at 1.25×.
- An injected fragment `403` released the real job. Keyboard Retry resumed at
  8201 ms with 879 Hz audio at 1.25×. This tests a denial response, not revocation.
- Chromium rejected invalid direct WebM bytes. Retry restored the original track
  and picture. Reviewed the stopped player at 390, 820, 1280 and 1920 px in both themes.
- The bundled Chromium refused H.264/AAC after successful HLS reads at a 280 kbps
  limit. The player explains the incompatible format. Phase 3's kids cap check
  verifies the decision, not decode. Automatic codec recovery and native playback
  remain open.
- `pnpm typecheck`, `pnpm test`, Phase 3 web and Phase 6 web with
  `PRISM_P6_ONLY=offline_replay,resume_on_launch,link_renewal,scrubbing` passed.
  The direct S3 film played through 26 s on a 20 s link with one renewal.

## Cycle 34: recover when the browser cannot read encrypted S3

At `ac1f010`, MinIO returned 200 but Chromium rejected the origin. Watch stopped
at “Failed to fetch” without loading a frame. Watch and Listen now try direct
delivery first. After a browser transport failure they request one new session
for the same file, position, tracks and limits without client decryption.
Closing the player cancels the fetch. Decryption errors stop playback even when
WebCrypto supplies an empty error message.

Rebuild the embedded worker as in Cycle 32, then run
`PRISM_P5_ONLY=s3_fallback python3 -Bu tests/e2e/run_phase5_web_e2e.py`.
The test uploads a VP9/Opus movie and MP3 tracks to MinIO, then signs in a
read-only member. It changes the origin header on real bucket responses.

- Direct Watch and Listen played and sought with **0 worker media bytes** each.
  With the wrong origin the movie resumed at 5.250 s. Both players sought to
  13.4 s and returned byte-exact `206` samples at offset 12345. The worker
  counted 517,449 and 361,007 bytes respectively, including each 64-byte sample.
- Revoking library access between the two requests produced 200 then 403 and
  zero worker media bytes. A readable bucket 403, corrupted ciphertext and
  closing during transfer each produced only the initial session.
- The browser still buffers the entire encrypted object on the direct path.
  These checks don't measure a relay, native decryptor or raw S3 failure.

## Cycle 35: keep file keys out of browser storage

At `650598b`, encrypted EPUB and PDF reads left one then two file keys in
`localStorage`. Reload kept both and two seeded legacy entries. CBZ and the
desktop mpv bridge also wrote keys. No path read them back. The shared client
now uses the session's key directly and removes old entries at launch and
sign-out. Offline sync still authorizes each download separately.

After rebuilding the embedded worker, run `python3 -Bu` with the following
scripts under `tests/e2e/`. The MinIO containers for these tests now use unique
names and loopback ports, with cleanup by the returned container ID.

- `run_phase2_web_e2e.py`: zero entries after EPUB, PDF, reload and sign-out.
  Reload kept the account and an unrelated setting. The encrypted MP4 and
  FLAC still matched their original SHA-256 hashes. The test reads the blob
  on `loadstart`, before Chromium releases unsupported H.264 on decode error.
- `run_phase4_web_e2e.py`: encrypted CBZ ranged reads, offline download and
  revocation passed. `PRISM_P4_ONLY=engine` passed with the mock mpv bridge
  and working HTML5 fallback. The full run stopped at the AirPlay button;
  `PRISM_P4_ONLY=tv` stopped at Skip Intro focus. Both use H.264/AAC in
  Chromium without those decoders. Keep both checks open for playback recovery.
- `PRISM_P5_ONLY=s3_fallback` with `run_phase5_web_e2e.py` passed all eight
  paths. `pnpm typecheck` and `pnpm test` passed (241 Vitest, 4 desktop).

## Cycle 36: encode HLS for clients without H.264 or AAC

At `3cdf340`, Phase 4 casting and TV both hit `DEMUXER_ERROR_NO_SUPPORTED_STREAMS`
on H.264/AAC MP4. A request listing only VP9 and Opus still got H.264 and AAC in
`init.mp4`. The worker now chooses the two encoders independently from the client's
codec lists. Direct delivery and remux still take priority. The decision reason names
the conversion. Browser recovery after the first failed attempt remains open.

- `RUST_TEST_THREADS=1 cargo test --locked -p prism-transcode -- --nocapture`
  passed 16 tests. FFmpeg decoded the playlist and each independent segment. For
  the 24 s, 24 fps baseline, VP9/Opus averaged 256,521 bps and peaked at 257,796
  bps per full segment under a 300,000 bps cap. At 64,000 bps it averaged 52,675
  and peaked at 53,508. After a 6.250 s seek at 24000/1001 fps, four 4.004 s
  segments and a 1.75175 s tail decoded with A/V start and end within 50 ms.
  AAC and Opus audio-only output also passed at 64,000 bps.
- With isolated MinIO, `RUST_TEST_THREADS=1 cargo test --locked -p prism-worker-lib
  --test audio_selection_test --test playback_and_transcode_test` passed three tests.
  The alternate FLAC track decoded at 880 Hz after conversion to Opus with both
  copied H.264 and encoded VP9. The copied first video packet matched the original.
  `cargo clippy --locked -p prism-transcode --all-targets -- -D warnings` passed.

## Cycle 37: keep noisy VP9 starts within the profile limit

At `fd55d9c`, the worker rejected the first segment of the Phase 3 kids-profile
fixture when converting it to VP9 and Opus. The first four seconds measured
562,144 bps against a 500,000 bps cap. Later segments fit. For capped VP9 the
worker now limits keyframe bursts and lets libvpx undershoot its target.
The segment size check and the picture dimensions are unchanged.

`cargo test --locked -p prism-transcode --test encoding vp9_starts -- --nocapture`
generates 12 s of noisy 640×360 VP9 at 24 fps with Opus. The three four-second
segments peaked at 430,136 bps. Six two-second segments peaked at 480,644 bps.
The manager served every segment and FFmpeg decoded both playlists. All 17
transcode tests, scoped formatting and strict all-target Clippy passed.

## Cycle 38: recover after browser codec rejection

Chromium could open a session for the Phase 4 H.264/AAC movies but never display
a frame. Watch now retries a codec rejection once with supported replacements.
Direct S3 offers a focused **Play through worker** action instead of automatically
moving media through the worker outside Watch Together. The cast controls remain
available. Closing or replacing HLS stops the old conversion.

After `pnpm --filter @prism/web build` and `cargo build --locked --bin prism-worker`,
run these scripts under `tests/e2e` with `python3 -Bu`:

- `run_phase4_web_e2e.py`: the TV web client decoded 320×180 after one retry and
  skipped the intro. Keyboard conversion of encrypted S3 resumed at 5.250 s and
  advanced to 5.418 s. Inspected the action at 390, 820, 1280 and 1920 px in both
  themes. Cast and AirPlay used simulated receivers, not physical devices.
- `run_phase7_audio_e2e.py`: forced two real H.264/AAC HLS responses. Both session
  IDs received DELETE 204. Manual retry played the selected file on track 2,
  paused at 7.330 s and 1.25×. A corrupt direct response still required manual retry.
- `run_phase3_web_e2e.py`: the 500 kbps kids case now checks moving video, not
  just the badge. Both encrypted Watch Together clients read directly from MinIO.
  `run_phase2_web_e2e.py` and `PRISM_P5_ONLY=s3_fallback run_phase5_web_e2e.py`
  passed, including zero worker media bytes on direct playback and no automatic
  retry on readable denial, corruption or cancellation.

`pnpm typecheck` and `pnpm test` passed (243 Vitest and four desktop tests).
Still test AirPlay disconnection during link creation and handback after failed local decode.

## Cycle 39: keep video previews private

At `2f6b311` a signed-out request and a reader whose library access had been revoked
both got HTTP 200 for the JPEG. The worker now checks both the JPEG and VTT against
live access and the attached video, not just the artifact ID. Neither can be assigned
as artwork or fetched as a Cast poster. Ordinary posters still work signed out.

- With isolated MinIO, `RUST_TEST_THREADS=1 cargo test --locked -p prism-worker-lib
  --test identify_and_import_test --test appearance_test --test cast_test
  --test launch_and_renew_test` passed 17 tests. Anonymous requests got 401, revoked
  and restricted viewers 404. A permitted duplicate returned 200 until its file went
  missing, changed fingerprint or lost its library attachment.
- `PRISM_P5_ONLY=mpv_sidecars,search_and_trickplay python3 tests/e2e/run_phase5_web_e2e.py`:
  Chromium decoded both players' local preview URLs and could no longer fetch them after
  close. The mpv bridge was simulated. HTML5 used bearer headers, no query secrets and
  private, non-cacheable responses, sought to 5.0 of 8.0 s, then played without a stale
  preview on a 404. The sidecar check now waits for the session's tracks before checking
  both labels. `PRISM_P6_ONLY=scrubbing python3 tests/e2e/run_phase6_web_e2e.py` passed
  the 21.0 s drag seek. Check long movie coverage next: the generator caps the sheet at 25 tiles.
- `pnpm typecheck`, `pnpm test` (244 Vitest, four desktop), web and worker builds,
  `cargo clippy --locked -p prism-db -p prism-worker-lib --all-targets -- -D warnings`
  and `pnpm generate:api` passed without contract changes.

## Cycle 40: cancel an AirPlay handoff in progress

On `157045d`, disconnecting audio or closing video before the worker replied left both
signed links usable five seconds later. Each source now owns its pending request and
metadata listener. A cancelled request returns local playback immediately. If a link
arrives later, the player revokes that link, not the current track's.

- `PRISM_P5_ONLY=airplay python3 tests/e2e/run_phase5_web_e2e.py` and
  `PRISM_P4_ONLY=casting python3 tests/e2e/run_phase4_web_e2e.py` passed against
  encrypted MinIO. Both late links went from HTTP 206 to 401. Audio stayed on its
  original blob past 12 s. A second handoff played at 12.5 s, survived collapsing
  Now Playing and replaced the link on Next. Handback advanced past 9.1 s on the
  new track. Both swaps kept 1.25× speed. WebKit events and the Cast SDK were simulated.
- Five of ten focused tests failed before the fix. All eleven now pass, including
  out-of-order replies, failed requests and reopening the same URL. `pnpm test`
  (249 Vitest, four desktop), `pnpm typecheck` and web and worker builds passed.

## Cycle 41: release Chromecast links during setup

On `b830304`, closing the sender before the link arrived left the direct endpoint
accessible after five seconds. A rejected receiver LOAD left a playing movie paused.
`useCasting` now tracks each attempt from the settings request through playback,
listens for disconnect before requesting a link and releases each resource on teardown.

- `PRISM_P5_ONLY=cast_receiver,airplay python3 tests/e2e/run_phase5_web_e2e.py`:
  a late direct link went from 200 to 401 without a LOAD. Rejected loads preserved
  play and pause. Disconnect during LOAD revoked the link before the SDK replied;
  late success left zero sender listeners and no Cast bar. A retry played encrypted
  video in a second Chromium context with two ranged MinIO reads and zero worker
  media bytes. Forced receiver failure moved traffic to the worker. The SDKs and
  wireless events were simulated, not physical receivers.
- `PRISM_P4_ONLY=casting python3 tests/e2e/run_phase4_web_e2e.py` passed signed
  video and audio, progress sync, disconnect and the local codec retry from 5.250 s.
- `pnpm typecheck`, `pnpm test` (249 Vitest, four desktop) and web and worker builds passed.

## Cycle 42: preview the whole movie

On `105cccd` the last cue for a two-hour movie ended at 4:10. Hovering at 98%
showed the red opening, and a 2.2 s clip ended with an empty tile. The worker now
spreads at most 25 frames across the runtime, down to a single frame for short
clips. Beyond 125 s it seeks to each sample in turn instead of decoding the
entire film. The raw samples total at most 540,000 bytes. A new probe replaces
old previews in place only after rendering and staging both files.

- `cargo test --locked -p prism-media --test trickplay_test` decoded synthetic
  H.264 previews at 0.2, 2.2, 29.125, 125.125 and 7200 seconds. All 25 movie
  cues were contiguous, the last covered 1:55:12 to 2:00:00 and each tile showed
  its expected scene. A missing source left both previous files intact.
- After `cargo build --locked --bin prism-worker`, run
  `PRISM_P5_ONLY=mpv_sidecars,search_and_trickplay python3 tests/e2e/run_phase5_web_e2e.py`.
  On a scanned two-hour VP9 WebM, Chromium's last preview changed from RGB
  (254, 0, 0) to (0, 0, 254). Clicking at 98% decoded (0, 0, 255) near 1:57:36.
  The short clip and simulated mpv checks also passed.
- All 91 `prism-media` tests, crate Clippy with warnings denied and the worker's
  `identify_and_import_test` with isolated MinIO passed.

## Cycle 43: keep the AirPlay receiver's last playback state

On `139f136` a disconnect before metadata reset a playing track to zero, paused at
1×. After a local decode failure, **Play through worker** requested 5.444 s even
though the receiver had reached 8.625 s. During a swap the player now holds the
intended position, speed and play state until metadata arrives. It uses the live
element after that, including a deliberate rewind to zero.

After building the web client and worker, run these with `python3 -Bu` in `tests/e2e`:

- `PRISM_P4_ONLY=casting` with `run_phase4_web_e2e.py`: the test used FFmpeg to
  decode the signed H.264 movie into VP9 for a simulated AirPlay target. Disconnect
  revoked the link (401) without starting HLS. Choosing conversion opened the same
  file at **8.625 s, paused at 1.25×**. Ordinary retry from 5.250 s still played.
- `PRISM_P5_ONLY=airplay,cast_receiver` with `run_phase5_web_e2e.py`: interrupting
  the signed audio request before metadata returned to the original track playing
  at 12.5 s and 1.25×. The next track returned at 9.1 s. The simulated custom
  Chromecast receiver still used two MinIO ranges and zero worker media bytes.
- `pnpm typecheck` and `pnpm test` passed (251 Vitest, four desktop tests).
  Physical receiver behavior remains unverified.

## Cycle 44: start encrypted playback before the whole file arrives

The browser now serves large encrypted files through a random URL owned by the
playing tab. The tab keeps the key and signed link, reads at most 512 KiB of
plaintext at a time and caches 2 MiB with standard 64 KiB chunks. In-flight reads
retain their chunks even when a seek evicts them. Small files (up to 2 MiB
encrypted) still use a blob. Native loopback playback is unchanged.

Build `@prism/web` and `prism-worker`, then run `python3 -Bu` with the following
scripts in `tests/e2e` against disposable MinIO and managed Postgres:

- `PRISM_P5_ONLY=s3_ranges,s3_fallback,cast_receiver,airplay run_phase5_web_e2e.py`:
  the same 80 s VP9/Opus clip needed one 14,065,487-byte GET before playback on
  `7995a2a` (1.686 s), versus nine ranges totaling 4,195,328 bytes (1.683 s).
  These are response lengths, not a browser memory measurement. After the 10 s
  link expired, seeking to 68.25 s took 38 ms and one renewal. The largest range
  was 524,416 bytes. MP3 playback started after 2,097,664 bytes and sought to
  280.5 s. Both used zero worker media bytes. Cross-chunk bytes matched the
  original. Closing cancelled a held request. The URL returned 410 after close
  and in another tab. Blocked service workers and CORS failures used authorized
  worker ranges, while HTTP denial and corruption did not trigger fallback.
- `run_phase3_web_e2e.py`: two Chromium viewers used only ranged MinIO GETs for
  the encrypted movie. Maximum spread was 14 ms after play, 13 ms after seeking
  to 40 s and 55 ms after a 1.3 s stall. Neither requested media from the worker.
- Phase 2 web and Phase 4 `casting` passed. `pnpm typecheck` and `pnpm test`
  passed (256 Vitest, four desktop tests). This does not establish native, relay
  or physical receiver performance.

## Cycle 45: retire the Cast receiver's local stream with its load

The old receiver put the signed URL and file key in a query parameter. Its URL
still returned `206` after fallback. The receiver now uses the tab-owned range
reader from Cycle 44. The credential endpoint sets `Cache-Control: no-store`.
Each new load cancels the last one, including unfinished credential lookups.
The receiver discards stale retries and reports failures without echoing URLs.

With the builds and Phase 5 command from Cycle 44, Chromium played the encrypted
clip in two MinIO ranges with zero worker media bytes. The random URL returned
`410` after replacement, stop, end, a shortened credential deadline and fallback.
A simulated CAF 104 at 8.25 s resumed on the worker past 8.5 s within five seconds.
With service workers blocked, a 517,577-byte encrypted clip played via a blob
revoked on stop. A 14 MB movie used worker `206` responses with no browser GET to
MinIO. These are real browser decodes with a simulated Cast SDK, not a TV test.

Both worker suites (`cast_receiver_test`, `cast_test`) passed all eight tests
against disposable MinIO. Focused strict Clippy, `pnpm typecheck` and `pnpm test`
passed (265 Vitest, four desktop tests). Receiver tests include a paused retry,
rejected retry, late lookup, blob expiry and missing service worker API.

## Cycle 46: isolate the Phase 6 browser renewal fixture

The browser test tried to delete a fixed-name container before starting MinIO
on all interfaces. It now uses the Phase 2 helper, a unique name and a loopback
port. Cleanup removes only the returned container ID and reports failures.
The HTTP diagnostics and renewal assertions no longer print signed URLs.

Two concurrent `PRISM_P6_ONLY=link_renewal python3 -Bu tests/e2e/run_phase6_web_e2e.py`
runs used separate ports and played to 26.1 and 26.2 s with one renewal apiece.
Both original 20 s links returned `403`. Forcing a third section to fail just
after launch removed its container and left both active IDs intact. Both runs
cleaned up. The older shell acceptance wrappers still need scoped cleanup.

## Cycle 47: keep a link renewal with its song or film

With the replacement MinIO request held open, Next started the local song at
20.59 s and 1.25×. The previous song's metadata listener sought the shared audio
element. Moving that seek to source assignment alone still carried a pending
20.44 s seek across loads. Each new load now sets its own start, including zero.
The playback controller owns renewal timers, events and late replies. A paused
film also advanced from 26.20 to 27.33 s during renewal because the video element
was set to autoplay. The swap now reapplies pause as well as play.

`PRISM_P6_ONLY=link_renewal python3 -Bu tests/e2e/run_phase6_web_e2e.py` with
the rebuilt web client and worker observed the next song at 0.26 s and 1×.
The film passed the first 20 s expiry and stayed paused at 26.16 s and 1.25×
through a second renewal. The original link returned `403`. Vitest also covers
cancellation while the renewal request is in flight. The Phase 5 browser checks
`airplay,mpv_sidecars,s3_fallback,s3_ranges` passed with simulated native bridges.

## Cycle 48: stop denied renewals and recover from outages

After a failed renewal the player used the old deadline, already in the past.
In `pnpm --filter @prism/web exec vitest run src/lib/linkRenewal.test.ts`, each
HTTP 400/401/403/404 case made 102 requests in 100 ms of simulated time plus one
foreground event. Each now makes one. Temporary failures get at most three more
attempts, spaced 1, 2 and 4 seconds apart. Closing playback cancels the timer.

`PRISM_P6_ONLY=link_renewal python3 -Bu tests/e2e/run_phase6_web_e2e.py` exercises
the rebuilt worker, Chromium and MinIO. An injected 503 retried after 1.04 s
without moving a paused film at 26.06 s and 1.25×. Removing the member's grant
produced one 403 per player and detached both sources. After restoring access,
Retry playback reopened the paused film at 9.25 s and 1.25×. Play resumed the
song at 23.61 s after its last reading of 23.38 s. Both requested fresh sessions.
All 12 `launch_and_renew_test` cases passed with MinIO. Real mpv recovery remains
untested.

## Cycle 49: isolate acceptance runs

The former name filter selected an unrelated `prism-test-` container. Phases 1–6
now allocate private directories, label Docker resources per run and publish
Postgres and MinIO on dynamic loopback ports. Cleanup checks only that run's
resources and compares Git status with the starting snapshot. The debug worker
embeds the web build so another Vite build can't remove the pages it's serving.

- `bash tests/e2e/test_acceptance_fixtures.sh`: before embedding, 19 of 202 UI
  requests failed during a rebuild. After, all 314 succeeded. A sibling worker,
  its managed Postgres, MinIO, volume, network and data survived normal exit,
  forced failure (23) and SIGTERM (143). All four cleanup audits passed.
- The Phase 2 and 4 Android build passed the JVM tests, produced the debug APK
  and contained all five required manifest entries (67,120 KiB of test data).
  The first concurrent Phase 6 run passed its tests but failed its Git audit
  when a Kotlin session file disappeared. Both Gradle outputs and Kotlin
  sessions now stay in the run's directory, verified during a second build.
- `PRISM_SKIP_PHASE2=1 bash tests/e2e/run_phase3_acceptance.sh` passed both
  database modes and the browser suite (74 MiB). Maximum sampled Watch Together
  spread was 48 ms local and 37 ms encrypted. The Phase 1 and 2 web suites,
  Phase 4 `casting` and Phase 5 `s3_fallback,s3_ranges` passed separately. The
  first Phase 5 run timed out loading navigation during a web rebuild.
- `PRISM_SKIP_PHASE5=1 RUST_TEST_THREADS=2 bash tests/e2e/run_phase6_acceptance.sh`
  passed independently on rerun, including both 364-file benchmark modes, all
  11 browser checks and the cleanup audit (5,532 KiB before cleanup). This did
  not rerun Phases 1–5 or resolve the TVOS.4 host mismatch.

## Cycle 50: switch quality during a full video encode

Previously `index.m3u8` had no variants. Eligible full encodes now produce a master
and two aligned qualities in one FFmpeg job. Both must start and keep advancing.
Asset names and bitrate checks use the session's actual playlists. On a 13 s
960×540 dual-track fixture at 2 Mbps, opening at 1250 ms and reading the index
took 212 → 275 ms H.264 and 334 → 460 ms VP9 (one sample each, not first frame).

- `cargo test --locked -p prism-transcode --test encoding adaptive_video -- --nocapture`
  decoded both masters, playlists and every fragment after a 6250 ms seek. At
  24000/1001 fps both qualities had identical track boundaries, gaps below 2 ms
  and A/V endpoints within 50 ms. Main/low media rates: 1,494,747/617,131 bps
  H.264/AAC and 1,654,638/640,570 bps VP9/Opus. Both rejected oversized segments.
- `python3 tests/e2e/run_phase7_adaptive_e2e.py` twice: at 5000 → 850 → 8000 kbps
  Chromium decoded 960 → 480 → 960 pixels at 0, 10 and 40 s, track 2 at 879 Hz,
  no post-start waiting, end 60.017 s. A different profile got 403. FFmpeg decoded
  track 1 (440 Hz) on both Cast variants. Revocation returned 401 for all seven
  assets. This exercised receiver URLs, not physical Cast hardware.
- All 19 transcode tests, strict Clippy for transcode and worker-lib and the
  worker playback, settings, audio selection, MinIO, renewal and Cast tests passed.
  `run_phase7_audio_e2e.py` showed 18 s instead of 24 s once after retry on a
  single-quality stream, then passed unchanged. Investigate growing playlists next.

## Cycle 51: seek beyond the generated video

On `a8560df` both Chromium timelines showed 2 s of a 24.008 s film while FFmpeg
was still working. Playback also returned 42 s for a six-second version when the
catalog said 42. The worker now uses the selected video's probe when available.
For End, starting FFmpeg at EOF returned 500. It now includes the final second
and reports the actual start. The hls.js player uses the full timeline and reopens
only outside the generated interval. Each player waits for its previous session
to close, including late replies, and discards superseded requests.

- `python3 tests/e2e/run_phase7_seek_e2e.py` twice with a paced FFmpeg, two-second
  segments and one conversion slot: one segment visible, 24.008 s duration. The
  in-range seek reused the stream. The paused jump reached the red frame at
  7.332 s in 0.58 and 0.68 s including a 0.30 s delay stopping the old job.
  Three arrows reached 22.33 s past a delayed reply. Home and a playing seek to
  20.5 s kept track 2 (879 Hz), 1.25× and saved completion at 23.999 s. The
  adaptive film needed one codec retry, then reached 40.5 s and End (60 s)
  paused. All six single-quality and four adaptive sessions closed each run.
- `run_phase7_audio_e2e.py` and `run_phase7_adaptive_e2e.py` passed, including
  960 → 480 → 960 with no stalls. All 19 worker tests in `audio_selection_test`,
  `playback_and_transcode_test`, `remote_transcode_test`, `launch_and_renew_test`
  and `transcode_settings_test` passed with isolated MinIO. Web typecheck, 156 web
  and UI tests and strict Clippy for media and worker-lib passed. The Phase 6
  `resume_on_launch,link_renewal,scrubbing` browser checks passed. Native HLS
  remains unverified.

## Cycle 52: play converted songs and audiobook parts

On `60dec4c` a 128 kbps kids profile playing a 256 kbps MP3 in Chromium got
media error 4. Listen handed the playlist to the audio element, which never
requested a segment. Watch and Listen now share hls.js loading, authenticated
asset requests, timeline handling and error reporting. Listen negotiates seeks
relative to the selected file, including after a chapter change. End used to
return 500 on audio with no video probe. The worker now reads the audio scan's
duration and leaves FFmpeg a final second to encode.

- `python3 tests/e2e/run_phase7_listen_e2e.py` passed twice with one slot and
  paced conversion. The 24.033 s song decoded at 439 Hz after one AAC → Opus
  retry. End and rewind stayed paused. Stopping the job returned 404 and Play
  resumed at 14 s. An injected 403 stopped playback without retry. Next started
  the direct 64 kbps song at zero (879 Hz measured at 0.11 and 0.13 s).
  A paused seek to 10 s requested 4,008 ms into part two. After seeking back,
  the book advanced naturally at 1.5× (662 Hz). All 12 jobs closed on each run
  and all four source digests matched.
- Phase 7 `audio`, `seek` and `adaptive` browser suites and Phase 6
  `listen_metadata,scrubbing,resume_on_launch,link_renewal` passed. Player and
  web typechecks, 200 unit tests, strict worker-lib Clippy and 16 worker tests
  across `audio_selection_test`, `launch_and_renew_test`, `phase2_listen_read_test`
  and `playback_and_transcode_test` passed. This does not prove native HLS.

## Cycle 53: authorize native HLS playback

On `85b486b` the signed-in master returned 200, but both variant playlists,
the initialization file and the first segment returned 401. Relative paths
lost the query token. `worker_hls` now also returns `native_hls_url` for
WebKit's native player, mpv and Apple TV. Relative assets keep a random
per-conversion path. The worker retains only its digest and logs route
templates. The usual bearer route and Cast links remain separate.

- `python3 tests/e2e/run_phase7_native_hls_e2e.py` passed twice on headless
  WebKit with Media Source disabled. Video rendered at 960 px wide and audio
  advanced. FFmpeg decoded 880 Hz from the adaptive master and both variants
  at a 2 Mbps cap, and 440 Hz from converted music at 128 kbps. Both stopped
  links returned 404. Debug traces contained neither secret. The first video
  clock sample varied from 0.31 to 18 s. This proves delivery, not timing.
- `launch_and_renew_test` checked wrong conversion, attempted account and
  stop access, 12 h expiry despite recent reads, refresh, sign-out, profile
  switch and switch back, sibling device, rating, bitrate, library removal
  and detached files. All 19 tests across that suite, `cast_test`, `metrics_test`,
  `playback_and_transcode_test` and `profiles_collections_test` passed with
  disposable MinIO. `db_integration` passed on managed and Docker PostgreSQL.
- Phase 7 Chromium `audio` and `listen`, 117 web and API tests, typechecks,
  API regeneration, strict Clippy for the three changed crates and three
  Swift core tests passed. The Swift resolver test checks paths, not playback
  on a TV. Native timing, mpv and car players still need separate checks.

## Cycle 54: keep native HLS on the file timeline

On `d595b14`, opening a growing playlist with six segments already available
started WebKit at 6 s instead of zero. It reported infinite duration. End did
nothing and seeking to 55 s landed at 2 s. Watch and Listen now apply the
initial position once at `canplay`. They add `stream_start_ms` to the native
clock, use the file runtime and reopen the conversion for seeks outside the
available ranges. Direct sources and hls.js keep their own clocks.

- `python3 tests/e2e/run_phase7_native_hls_e2e.py` with Media Source disabled
  and FFmpeg paced at 1.5×: first sample 0.266 s. Rewinding within the playlist
  reused the job. End, rewind and Home reached 60, 55 and 0 s paused at 1.25×.
  A playing jump reached 30.260 s. Switching soundtracks used a remux starting
  at 20,834 ms. WebKit sought another 9.494 s and saved 30,328 ms with track 1,
  the right percentage and 1.25× speed. The scrubber worked without previews.
  Music reached 24.023 and 19.023 s paused, resumed and returned to the start.
  All ten timing-test jobs closed with one slot.
- Player and web typechecks, 203 unit tests, the web and embedded worker builds,
  and Phase 7 Chromium `seek`, `listen`, `audio` and `adaptive` passed. Adaptive
  width changed 960 → 480 → 960 without stalls. Phase 5 `airplay`,
  `search_and_trickplay`, `up_next_and_audiobook_prefs` and Phase 6
  `listen_metadata`, `resume_on_launch`, `link_renewal`, `scrubbing` passed.
  Simulated AirPlay does not prove receiver handoff. Check subtitle timing,
  multi-client drift and native devices separately.

## Cycle 55: recover when mpv accepts a file but can't play it

`loadfile` succeeded for a missing movie. When the failure arrived before the
command returned, Watch stayed on an empty stage. A later failure looked like a
missing subtitle. The Rust engine now distinguishes fatal playback errors from
sidecar notices. The player keeps the last event of each kind for late listeners
and clears them on load. Direct failures switch once to HTML5. A failed running
conversion waits for **Retry playback** instead of silently replacing a stopped job.

- Set `PRISM_TEST_LIBMPV_PATH` to the library file. For a bundled macOS library,
  set `DYLD_FALLBACK_LIBRARY_PATH` to its frameworks directory for the Rust test.
  `cargo test --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --test mpv_headless -- --nocapture`
  passed with real libmpv and separately with the default loader error. An explicit
  library must now decode. HEVC, AV1 and MKV started at 500 ms, sought to 1,200 ms
  paused (±50 ms), then reached EOF. MKV switched to Japanese audio (mpv ID 2,
  file index 3) and an external WebVTT track alongside embedded SRT. The separate
  C stand-in still covers the encrypted loopback route.
- Build the embedded web worker and
  `cargo build --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --example mpv_bridge`.
  `python3 tests/e2e/run_phase7_mpv_e2e.py` connects Chromium's desktop adapter
  to the Rust engine over stdio. A real HTTP failure (-13) arrived before the
  load returned and HTML5 advanced. After a successful native play, the worker
  saved commentary at 7,332 ms and 1.25×. Replaying the same error midstream
  restored the paused red frame in HTML5 at 7.332 s and 1.25×. Playback measured
  879 Hz and closing released the job. This tests neither Tauri's window surface
  nor physical audio output (`vo=null`, `ao=null`).
- Desktop Clippy, player and web typechecks, 204 unit tests, Phase 4 `engine`,
  Phase 5 `mpv_sidecars` and Phase 7 `audio` passed. Next: native mpv HLS timing.

## Cycle 56: seek and change soundtracks in mpv conversions

On `3f17276`, mpv reported position zero but requested segment 3 first when
six two-second segments were available. It showed 5,973 ms for a one-minute
movie and offered the adaptive variants as soundtracks. mpv now starts at
segment 0. The player adds the conversion offset to the native clock, uses
the file runtime for progress and asks the worker for the selected soundtrack.
It never treats the length of a growing playlist as the full runtime.

- Repeat Cycle 55's `run_phase7_mpv_e2e.py` with the updated bridge and worker.
  A loopback observer recorded `seg_main_00000.m4s` first. The scrubber showed
  60 s. A paused jump reached 30,521 ms with native time zero. Home rewound
  during play. After a paused jump to 29 s, switching to track 1 preserved
  1.25× speed and mapped 20,834 ms of keyframe offset plus 8,166 ms of mpv
  time. FFmpeg decoded 440 Hz from that playlist. Seeking to 24 s and back to
  the last paused frame reused the job. The worker saved 29,000 ms with the
  right percentage and track. All five jobs closed with one slot. Stopping a
  sixth job before mpv opened it showed Retry without another conversion.
- Desktop Clippy, real and stand-in `mpv_headless`, player and web typechecks,
  206 unit tests, web and worker builds, Phase 4 `engine`, Phase 5 `mpv_sidecars`
  and Phase 7 native WebKit passed. This still uses null video and audio output.
  Next: check the actual Tauri video surface.

## Cycle 57: show the mpv picture in the macOS window

On `be2fc8a`, the native handle used to clear the WebView was its parent.
Even with the surface attached to the right parent, the installed libmpv's
window output crashed in Vulkan initialization. On macOS the app now asks
libmpv to render software frames on a dedicated thread, then presents the
latest frame beneath the actual WKWebView. The display buffer is capped at
3,840 pixels on the longer side. Stop releases the view and renderer before
destroying the mpv handle. A cancelled open cannot install a late engine.

- On macOS, set `PRISM_LIBMPV_PATH` to a real library and, if needed,
  `DYLD_FALLBACK_LIBRARY_PATH` to its dependency directory. Run
  `cargo run --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --example mpv_window`.
  The hidden Tauri window uses the app's WebView configuration and a blank
  page. AppKit read back red during playback, blue paused at 2,500 ms, green
  from an external ASS drawing, then blue again with subtitles off after
  resizing from 960×600 to 390×700. H.264 MKV, HEVC MP4 and AV1 MP4 all
  passed with the local IINA library. No image view remained after each close.
- Desktop Clippy, `mpv_headless` with and without the real library, and both
  `run_phase7_mpv_e2e.py` scenarios passed. The window test is silent and
  does not run the web client. Still test packaged controls, sound, HDR,
  sustained high-resolution playback and Windows/Linux output. Next: replay
  after natural EOF.

## Cycle 58: replay a finished video in mpv

On `e168fc4`, mpv unloaded the file at the end on macOS. Seek returned
`-12` and Play did nothing. The engine now holds the last frame and reports
one end per play. Watch saves the last measured position immediately. A late
timestamp no longer cancels replay. An explicit seek still takes precedence.
If a conversion starts after zero, Play requests a new window in the playing
state instead of unpausing the old one.

- Repeat the `mpv_headless`, `mpv_window` and `run_phase7_mpv_e2e.py` commands
  from Cycles 55 and 57. HEVC, AV1 and MKV finished twice. The MKV retained
  Japanese audio and external WebVTT. In the hidden macOS window all three
  blue final frames changed to red 208 ms into replay at 390×700.
- Chromium with real libmpv saved 23,917 ms of 24 s before closing and replayed
  without reloading. Seeking to 7,332 ms cleared completion. A conversion
  starting at 58 s saved 59,938 ms of 60 s and restarted at zero. Both kept
  the selected audio and 1.25× speed. All four conversion jobs closed with
  one slot. Desktop Clippy, the loader failure path, player/web typechecks,
  208 unit tests, both builds, Phase 4 `engine` and Phase 5 `mpv_sidecars`
  passed. Next: align external subtitles after a conversion seek.

## Cycle 59: keep desktop subtitles in sync across conversions

On `823e91e`, a far seek lost the selected sidecar. Full-file cues also ran
late by the start of the playlist. The bridge now identifies a sidecar by its
worker ID, not its position in mpv's track list. It applies the playlist's
actual start as a negative subtitle delay and resets the delay on direct play.
The controls also reflect successful play and pause commands when mpv combines
notifications. Before the fix, replay advanced to 292 ms while still showing Play.

- Repeat the Cycle 55 and 57 commands with the updated bridge, window and worker.
  The 23.20–23.47 s ASS drawing never appeared in a four-second fMP4 playlist
  starting at 20,834 ms before the fix. The hidden macOS window now showed blue
  at 2,083 ms, green at 2,417 ms and blue again at 2,750 ms. A separate paused
  seek in this short local playlist hit early EOF. Investigate that separately.
- In Chromium with real libmpv, French moved from track 2 to 1 at 30,438 ms,
  Off survived rewind, and English stayed selected after a soundtrack change
  at 29,000 ms (20,834 + 8,166 ms, 440 Hz). All five jobs closed. Direct replay
  passed three times and the offset replay closed all four jobs. Desktop Clippy,
  both `mpv_headless` modes, 209 player/web tests, typechecks, both builds,
  Phase 4 `engine` and Phase 5 `mpv_sidecars` passed. Next: browser cue timing
  and selection on seek, soundtrack change and fallback.

## Cycle 60: keep browser subtitles on movie time

On `a0212e8`, WebKit lost French on a far seek. Selecting it again at 55 s
showed the opening line. Chromium reverted to English after a soundtrack
change and after mpv fell back to HTML5. Watch now carries the subtitle file
ID or Off across sessions for the same version. It restores the choice at
`canplay`, after the browser picks its defaults. A load that fails before
then can't overwrite the choice. Only native HLS needs cue times shifted:
the browser clock starts at the playlist's first frame, not the file's.

- Build the embedded worker and mpv bridge as in Cycle 55. Run
  `python3 tests/e2e/run_phase7_native_hls_e2e.py`. WebKit had no active cue
  at 60 s, the ending at 55 s and the opening after Home. At 30,341 ms both
  converted SRT and newly selected WebVTT showed the middle line on the
  remux (20,834 + 9,507 ms). All ten conversions closed with one slot.
- Run `run_phase7_seek_e2e.py`, `run_phase7_audio_e2e.py` and
  `run_phase7_mpv_e2e.py` in the same directory. Chromium kept French on the
  7.332 s red frame through a seek and real mpv fallback (879 Hz, 1.25×).
  Off survived rapid seeks and rewind. The default English cue appeared on
  first play. French survived a stopped job, corrupt direct input and two
  incompatible formats on retry. Phase 4 `engine`, Phase 5 `mpv_sidecars`,
  both typechecks and 209 player/web tests passed. Next: short fMP4 seeks.

## Cycle 61: seek inside short mpv conversions

On `b002a8f`, seeking to 2,500 ms in a four-second fMP4 playlist ended the
movie. Changing audio at the same point in an eight-second movie opened a
worker remux at 2,000 ms but advanced another 2,016 ms instead of 500 ms.
Seeking before mpv cached the opening frames could leave FFmpeg with a
partial packet. mpv now caches HLS even at offset zero. On a nonzero local
start, it buffers up to one second and decodes from the opening keyframe,
then restores normal buffering and seeking. Paused seeks send even small
position changes without waiting for the next playback update.

- Repeat the hidden macOS `mpv_window` example from Cycle 57. Paused seeks
  showed the green ASS overlay at 2,500 ms, blue at 2,667 ms and red at
  500 ms. In a separate 20-case local/HTTP test with and without audio,
  B frames and subtitles, all ten local seeks ended early before the fix.
  All 20 landed within 23 ms afterward.
- Repeat Cycle 55's `run_phase7_mpv_e2e.py`. Switching tracks while paused
  reached 2,001 + 516 ms and 7,000 + 835 ms for targets of 2,500 and
  7,790 ms. Neither reported EOF. The minute-long stream still replayed,
  and every conversion closed. Both `mpv_headless` modes, desktop Clippy,
  209 player/web tests, both typechecks, web and worker builds, Phase 4
  `engine` and Phase 5 `mpv_sidecars` passed. Next: direct S3 link renewal.

## Cycle 62: keep mpv tracks and pause on S3 link renewal

On `381baee`, replacing a paused movie's link switched audio from track 1
to 2 and sent Play followed by Pause. Reloading a movie with sidecars made
mpv reset track selection, even with the track ID passed to `loadfile`.
Prism now leaves pause alone during renewal and reapplies the native IDs
after the file opens. Sidecars still use the worker's file ID. A separate
paused start opens the file paused, including after a failed renewal.

- Build as in Cycle 55 and run `python3 tests/e2e/run_phase7_renewal_e2e.py`
  with Docker MinIO. On two runs with ten-second links, real headless mpv
  held 7,333 ms, track 1 and French with no unpause event. The playing
  renewal kept Off and track 1. The first reported positions were within
  167 ms of the requests. The native clock advanced at 1.55× and 1.48×
  for 1.5×. The original link returned 403. Revoking the grant stopped
  mpv on one denied renewal. After access returned, Retry opened a new
  session paused at 19,042 and 19,292 ms and saved the soundtrack and rate.
- Chromium with WebM and WebKit with MP4 kept the French cue and then Off
  at 7.330 s and 1.5×. Real `mpv_headless` kept embedded SRT and Japanese
  audio on MKV renewal, mpv ID 2 and file index 3. The default loader test,
  hidden macOS window, desktop Clippy, 210 web/player tests, both typechecks,
  Phase 7 mpv suite, Phase 4 `engine`, Phase 5 `mpv_sidecars` and Phase 6
  `link_renewal` passed. Next: a 403 before renewal left Chromium paused
  without an error even after the replacement link loaded.

## Cycle 63: recover when storage refuses a link early

At `b30cf6e`, a 403 at startup left both Chromium players paused at zero
without an error, even after the scheduled renewal succeeded. Watch and
Listen now renew on a media error, using the last good frame or the queue's
file-relative position. A second failure stops playback until the user retries.
Chromium can emit `timeupdate` with old played ranges before loading any data.
Only a running clock past the recovery point earns another automatic attempt.

- `python3 -Bu tests/e2e/run_phase7_renewal_e2e.py` strips the signature on
  requests to disposable MinIO until the worker reauthorizes the session.
  After one renewal, Chromium passed 0.6 s of video in 0.86 s and audio in
  0.65 s. WebKit took 1.13 and 1.05 s. Two refused links produced one
  renewal and an error. Retry survived another refusal, kept the film paused
  at 7.33 s with French captions at 1.5× and resumed the song from 7.33 s.
  Closing either player discarded a held success response in both browsers.
- The scheduled browser and real mpv cases passed, as did 212 web/player
  tests, both typechecks, the web and embedded worker builds, Phase 5
  `airplay,s3_fallback,s3_ranges` and Phase 6 `link_renewal`. Revoking access
  still stopped each player on one 403 from the worker.

## Cycle 64: skip marked sections in either Watch player

On `84e9298`, a seven-second intro had no button 792 ms into mpv playback.
HTML5 received an edited end of 7,330 ms but still sought to 5,500 ms. The
overlay now uses the active player's file clock and the latest marker range.
Up Next and Skip sit above the controls even when the bar wraps. Space activates
the focused button instead of toggling playback.

- Repeat Cycle 55's `python3 -Bu tests/e2e/run_phase7_mpv_e2e.py` with real
  libmpv. Both engines landed at 7,330 ms while paused despite an older reply
  arriving last. mpv skipped a recap and preview, automatically skipped credits
  and let the viewer rewind. With one conversion slot, auto-skip and a manual
  skip opened streams at 30 and 47 s. Home stayed at zero. All four jobs closed.
  A separate direct and converted credits test reached EOF and saved 16,000 ms.
- Phase 3 web passed, including automatic intro skip and Watch Together within
  47 ms after an encrypted stream stalled. Phase 4 `engine,tv,casting`, Phase 5
  `mpv_sidecars,up_next_and_audiobook_prefs,search_and_trickplay`, 212 web/player
  tests, typechecks and both builds passed. `PRISM_P7_SHOTS` showed clear skip
  buttons at 390/820/1280/1920 px in both themes but unreadable light-mode mpv
  menus. The headless bridge checks controls, not the packaged Tauri picture.

## Cycle 65: read the mpv menus in both themes

Audio, Subtitles and Speed inherited white text from the dark player bar
even on light fields. On `7504e50` their light-mode contrast was 1.03:1.
Using the theme's field text color gave 19.2:1 in light and 19.1:1 in dark.

- Repeat Cycle 55's `python3 -Bu tests/e2e/run_phase7_mpv_e2e.py` with
  `PRISM_P7_SHOTS` set to a temporary directory. All three fields stayed
  visible at 390/820/1280/1920 px. Screenshots confirmed the labels. The
  headless suite exercised track changes, subtitles, speed, skips and replay.
- Phase 7 `audio`, Phase 4 `engine`, Phase 5 `mpv_sidecars`, 212 web/player
  tests, both typechecks and the web and worker builds passed. Separately,
  tapping Skip Intro at 390 px reached 20.379 s instead of 7.330 s in HTML5.
  Next: separate the seek bar and the skip button.

## Cycle 66: keep Skip Intro clear of the timeline

At 390 px the browser timeline covered 24 of the button's 32 pixels.
Tapping its center sought to 20.379 s instead of 7.330 s. At 820 px the
timeline still intercepted the center. The timeline now sits in the same
stack as Skip and Up Next, below both, above the browser controls.

- Repeat Cycle 55's `python3 -Bu tests/e2e/run_phase7_mpv_e2e.py`. Chromium
  touch input sought to 3.5 s and Skip Intro decoded the red frame at 7.330 s
  while paused at 1.25× at all four widths. Screenshots in both themes
  showed separate targets. This used emulated touch, not a phone.
- Phase 7 `seek` and `native_hls`, Phase 5 `search_and_trickplay` and
  `up_next_and_audiobook_prefs`, 212 web/player tests, both typechecks and
  the web and worker builds passed. The two-hour preview at 98% matched the
  decoded blue frame and Play now opened the next episode.

## Cycle 67: seek beyond mpv's local HLS buffer

With 75 ms of delay per segment, mpv reported a 300 s movie and accepted
a seek to 295,330 ms. It reported the requested time, then EOF. Another
seek to 212,333 ms landed at 23,979 ms. Prism now uses mpv's actual HLS
seek ranges to decide when to reopen the worker stream. For a growing
playlist without a range yet, it uses the buffered end. Missing cache data
still lets mpv try. On a completed playlist with a nonzero local start, mpv
buffers through the opening keyframe range before seeking. A growing stream
can start with its first segment instead of waiting for the next keyframe.

- Repeat Cycle 55's bridge build and `python3 -Bu tests/e2e/run_phase7_mpv_e2e.py`.
  The 320×180 remux had six-second keyframes and only 3 of 50 segments
  fetched. Skip Intro reached 295,334 ms paused in 264 ms on a repeat run.
  Playback continued to 295,668 ms. Rewinding saved 265,668 ms, track 1
  and 1.25×. FFmpeg measured 439 Hz. All four jobs closed with one slot.
  The growing remux reused its session for both five-second seeks.
- Both `mpv_headless` modes, desktop Clippy and Cycle 57's hidden macOS
  `mpv_window` passed. The 300 s test uses headless libmpv and Chromium;
  the window test separately read back H.264, HEVC, AV1 and short HLS frames.
  `python3 -Bu tests/e2e/run_phase7_adaptive_e2e.py` decoded both Cast
  variants and switched 960 → 480 → 960 in Chromium without stalls.

## Cycle 68: discard incomplete HLS conversions

FFmpeg 8.1.2 returned success and a 16 s playlist for a 24 s fast-start MP4
cut one byte before packet 161. With `-xerror` it still wrote `ENDLIST` but
exited 183. Prism now waits for a successful exit before accepting a closed
playlist and checks every duration and file in each finished quality. A growing
playlist still starts with one segment per quality. Removing the second segment
during a remux used to leave the stream available for replay. Both failures now
release the output and the only conversion slot. Cutting at the exact packet
boundary still gives a clean EOF with no FFmpeg error. This is not a general
test for truncated source media.

`cargo test --locked -p prism-transcode` passed 22 tests. The three new
`lifecycle` cases passed three more runs. The stall test blocked a real FFmpeg
HTTP read and advanced Tokio's clock past two minutes while fetching the playlist.
The worker dropped the listener and accepted another job. With disposable MinIO
and managed Postgres, all 29 worker tests passed across `playback_and_transcode`,
`remote_transcode`, `cast`, `cast_receiver`, `audio_selection`, `dashboard`,
`transcode_settings` and `launch_and_renew` with the `_test` suffix. Strict
all-target Clippy passed for both crates. `python3 -Bu tests/e2e/run_phase7_adaptive_e2e.py`
decoded both Cast qualities and switched 960 → 480 → 960 in Chromium with no
stalls through 60.017 s. `python3 -Bu tests/e2e/run_phase7_seek_e2e.py` landed
at 7.332 s in 0.84 s and closed all ten single and adaptive jobs.

## Cycle 69: remove abandoned HLS replays on restart

On `16fd68e`, killing the worker after a 12 s remux left three private segments
totaling 1,045,359 bytes after restart. Each new session now holds an exclusive
lock on a marker matching the worker and session. Startup removes only recognized
files inside an abandoned, matching directory. Recovery skips links, moved or
mixed directories, live leases and other workers' output.

`bash tests/e2e/run_phase7_recovery_e2e.sh` passed twice with disposable external
Postgres. A second worker started against the same data without interrupting
440 Hz replay. The session directory was mode 0700 and the marker request returned
400. After SIGKILL and restart the directory was gone, the old playlist returned
404 and a new stream decoded at 440 Hz. The original hash and unrelated files
were unchanged. Both audits passed at 1,192 KiB before cleanup. The crash occurred
after FFmpeg finished, not during a running encode.

`cargo test --locked -p prism-transcode` passed 25 tests, including repeated
recovery with interrupted writes. The same 29 worker tests as Cycle 68 passed
with managed Postgres and disposable MinIO. Strict all-target Clippy passed for
both crates.

## Cycle 70: choose HLS storage without risking direct play

On `5c7f87c` the worker ignored `PRISM_TRANSCODE_TEMP_DIR` and returned 200
using the default disk. A file in place of the default folder stopped the entire
worker with OS error 17. With a configurable location, FFmpeg also treated `%d`
in `50%done` as a filename pattern and exited 254. FFmpeg now runs inside its
session directory with fixed output patterns and absolute local inputs.

`bash tests/e2e/run_phase7_recovery_e2e.sh` passed with external Postgres. Direct
play matched the original hash while three conversions failed without leaking
the path or filling slots. Removing the obstruction allowed 440 Hz playback
without restart. `--transcode-temp-dir` beat the environment, including spaces
and literal `%d`. Shutdown cleared the chosen output. A blocked default path
also allowed first run with managed Postgres. The two `desktop_smoke` tests
passed with MinIO and a custom folder created by the desktop daemon.

The 25 transcode and 29 worker tests from Cycle 69 passed, as did strict
all-target Clippy for both crates, `prism-worker` and desktop. The adaptive and
seek scripts from Cycle 68 reached 60.017 s with no stalls, decoded the paused
7.332 s frame in 0.69 s and released ten jobs. `bash tests/e2e/test_acceptance_fixtures.sh`
found FFmpeg by its working directory even without a fixture path in the arguments.
All cleanup checks passed, including 407 UI loads during a rebuild.

## Cycle 71: set the HLS idle timeout

On `c930e52` the worker rejected `idle_timeout_minutes` with HTTP 422 and
kept every replay for 15 minutes. Admin → Server → Playback now accepts 1–120
minutes for new sessions. Existing installs still default to 15. Older clients
can change the other two settings without overwriting a saved timeout.

`bash tests/e2e/run_phase7_recovery_e2e.sh` removed a one-minute replay in
60.01 s and returned 404 for its playlist. A rejected request at 30 s didn't
extend it. A second replay with a successful segment read at 30 s and both
15-minute sessions (before the change and after reset) still decoded 440 Hz.
The source hash matched and shutdown cleared the remaining output.

`python3 -Bu tests/e2e/run_phase7_web_e2e.py` passed keyboard validation,
503 retries, reload, touch cancel and reset. Reviewed the summary and dialog
at 390, 820, 1280 and 1920 px in both themes with reduced motion. All 25
transcode tests, 30 worker tests (Cycle 70 suites plus the new legacy PUT case)
and both `db_integration` modes passed with isolated fixtures. Strict Clippy
passed for core, protocol, db, transcode and worker-lib. `pnpm typecheck`,
`pnpm test`, `pnpm build` and repeat `pnpm generate:api` passed.

## Cycle 72: stop FFmpeg when the worker dies

On `1169f28`, killing the worker after the first VP9 segment left FFmpeg
running for 7.27 s. It wrote two more segments. The standalone and desktop
binaries now run a headless helper for each HLS conversion. A private pipe
carries the arguments and signals worker loss. The helper stops and waits for
FFmpeg. Its own command line contains no input path or loopback link.

`bash tests/e2e/run_phase7_recovery_e2e.sh` on macOS with external Postgres
measured 0.03 s from SIGKILL to release of a lock held by the paced encoder.
Only one segment existed. Restart removed it, refused the old URL and decoded
440 Hz. DELETE and SIGTERM also released running encoders. An empty worker
`PATH` produced a redacted 500 with an FFmpeg installation hint and no output.
`bash tests/e2e/test_acceptance_fixtures.sh` detected a helper by its working
directory. Cleanup audits passed. The debug desktop binary's helper stopped a
30 s sine conversion on pipe close and returned success for a finished 0.4 s
clip. This doesn't prove packaged app or other OS behavior.

All 25 transcode, 30 worker (Cycle 71) and two `desktop_smoke` tests passed,
as did strict all-target Clippy for transcode, worker-lib, worker and desktop.
Cycle 68's adaptive and seek commands switched 960 → 480 → 960 without stalls
through 60.017 s, decoded the paused 7.332 s frame in 0.60 s and closed ten jobs.

## Cycle 73: budget completed HLS replays

On `6b31955`, three finished remuxes kept 2,835,996 bytes past a minute of
inactivity despite a 2 MiB budget. The worker now counts output as it validates
each finished playlist. It trims by last successful read, never during encoding
or within a minute of use. A reduced budget applies on the next conversion.
The smaller `replay_cache` regression fixture went from 2,320,206 bytes to
1,546,804. A single replay larger than its budget survived three reads 50 s
apart and expired once reads stopped. This doesn't bound active disk usage.

`bash tests/e2e/run_phase7_recovery_e2e.sh` passed twice. With a 4 MiB budget
the oldest of five streams returned 404 and its files disappeared. Four
1,046,950-byte streams still decoded at 440 Hz. Both cleanup audits passed.
`python3 -Bu tests/e2e/run_phase7_web_e2e.py` covered keyboard, touch, errors,
reload, reset and two simulated older worker responses. Reviewed the summary
and dialog at 390, 820, 1280 and 1920 px in light and dark. Cycle 68's adaptive
and seek commands switched 960 → 480 → 960 without stalls, decoded the paused
7.332 s frame in 0.62 s and closed ten jobs.

All 28 `prism-transcode` tests, the 30 Cycle 71 worker tests with isolated
MinIO and both `db_integration` modes passed. An old zero cache value initially
blocked settings reads. Both database modes now use 4096 MiB for out-of-range
stored budgets. Invalid writes still fail. Strict all-target Clippy passed for
core, protocol, db, transcode, worker-lib and worker. `pnpm typecheck`, `pnpm test`,
`pnpm build` and repeat `pnpm generate:api` passed.

## Cycle 74: reject short HLS writes even when FFmpeg succeeds

On `29e63cd`, limiting only the encoder to 65,536 bytes per file produced
HTTP 200 and three segments of exactly that size. FFmpeg 8.1.2 wrote a closed
playlist without reporting a failure. Decoding it with `-xerror` exited 183.
The worker now checks top-level fMP4 box lengths and required pairs at startup,
at completion for every quality, and on the actual bytes sent to players and
Cast. Disk checks seek past the payload. This catches incomplete writes, not
every kind of damage inside a complete box or clean EOF on short input.

`bash tests/e2e/run_phase7_recovery_e2e.sh` returned `500 transcode_error`
with storage advice for the same write limit. Cutting one byte from a replay
segment and truncating a live initialization file also stopped the affected
jobs without returning broken media. A fresh stream decoded 440 Hz without
restart. Originals, unrelated paths and the cleanup audit passed. This used
`RLIMIT_FSIZE` on macOS, not an actual full disk.

Cycle 68's adaptive and seek commands decoded both Cast qualities, switched
960 → 480 → 960 without stalls through 60.017 s, reached the paused 7.332 s
frame in 0.61 s and closed all ten jobs. `cargo test --locked -p prism-transcode`
passed 30 tests, including loss of a byte from a later segment before FFmpeg
finished. The 30 Cycle 71 worker tests passed with isolated MinIO. Strict
all-target Clippy passed for transcode, worker-lib and worker.

## Cycle 75: use VideoToolbox and report the encoder that started

On `9aedbd8` the Mac worker invoked only `libx264` for an uncapped MPEG-4
conversion. Automatic H.264 now tries `h264_videotoolbox -allow_sw 0` on
macOS. A failed startup can retry once in software, in the same slot, after
reaping the process and clearing only its HLS files. The session and dashboard
share the reason from the attempt that delivered playable media. Capped H.264
stays on `libx264` pending rate tests. VP9, copies and audio keep their paths.

With the embedded worker built as in `tests/e2e/acceptance_fixtures.sh`, run
`python3 -Bu tests/e2e/run_phase7_encoder_e2e.py --require-videotoolbox`
and repeat with `--s3` for disposable MinIO. FFmpeg 8.1.2 decoded all five
fragments per quality independently at 960 and 480 pixels. Both started on
keyframes at 0.021 s and every 4 s thereafter, with 440 Hz on the selected
nondefault track after a 6.250 s seek. With MinIO, a missing encoder and a
stalled startup recovered in 0.263 and 15.238 s. Injected storage failure and
process death after publication did not retry. The 2 Mbps case used software.
The tests checked anonymous denial, session removal, original files and the
dashboard reason. Reviewed the fallback row at 390/820/1280/1920 in both themes.

Three alternating runs per encoder of the same local FFmpeg commands on this
24 fps clip (17.75 s output) gave median elapsed / process CPU seconds of
0.375 / 3.311 for `libx264` and 0.760 / 0.962 for VideoToolbox. Less CPU,
not faster completion. Both playlists decoded each time. The Cycle 74 recovery,
adaptive and seek runs passed, including 60.017 s without stalls and ten jobs
stopped. All 30 transcode and 30 focused worker tests, strict Clippy for the
same three crates, `pnpm typecheck`, `pnpm test` and `pnpm build` passed.
Two `pnpm generate:api` runs gave identical changes.

## Cycle 76: choose automatic or software H.264

On `8178eb1` the Admin dialog had no encoder control. With the Cycle 75
commands on local storage and MinIO, Playwright selected Software only and
observed one `libx264` process with no hardware attempt. Resetting while the
playlist was still growing left that session intact. FFmpeg decoded five
fragments per quality with the selected 440 Hz track after a 6.25 s seek.
The next uncapped session tried VideoToolbox again. The dashboard reported
software only as distinct from software fallback.

`python3 -Bu tests/e2e/run_phase7_web_e2e.py` covered reload, retries, cancel,
keyboard, touch, reset and exact saves against three simulated older APIs. Reviewed
the row and dialog at 390/820/1280/1920 in both themes. The first desktop layout
hid the encoder hint below the fold. The dialog now uses the available height.
`bash tests/e2e/run_phase7_recovery_e2e.sh` passed with a 60.15 s idle expiry
and clean audit. The 30 transcode and 30 focused worker tests passed, including
`transcode_settings_test` for restart, permissions, legacy writes and invalid
input. Both `db_integration` modes preserved an unknown stored encoder on an
older client's save. Strict Clippy passed for core, protocol, DB, transcode,
worker and worker-lib. Two API generations agreed. `pnpm typecheck`, `pnpm test`
and `pnpm build` passed, followed by the web checks again after the layout fix.

## Cycle 77: choose a hardware encoder and recover on startup

On `49bc9d8` the worker returned 422 for `prefer_nvenc`. Admin now offers
five named H.264 choices without requiring a successful discovery probe. A
device permission error used to look like an unreadable file. A failed device
initialization now permits one software retry. Input denial and storage errors
still stop the job without a retry.

Repeat the Cycle 75 local and MinIO commands. Playwright selected each backend.
FFmpeg 8.1.2 encoded both qualities with VideoToolbox. This Mac lacks the other
four encoders. Each attempted the selected backend, then ran `libx264` once.
Both qualities decoded five independent fragments with matching starts and the
selected 440 Hz track after a 6.25 s seek. The dashboard matched each attempt
that delivered video. A 2 Mbps cap with NVENC selected launched only `libx264`.
Injected device denial recovered. Injected input denial and full storage did not
retry or expose the private path.

On MinIO the explicit VideoToolbox session opened in 0.382 s. The four
unavailable backends recovered in 0.244–0.263 s. The Cycle 76 web and recovery
commands passed, including four older settings APIs and 60.04 s idle expiry.
Reviewed the dialog and summary at all four widths in light and dark. All 32
transcode tests, 30 focused worker tests, both DB modes and Cycle 76's Clippy,
API regeneration and pnpm checks passed.

On a worker with NVIDIA hardware and a matching FFmpeg build, run
`python3 -Bu tests/e2e/run_phase7_encoder_e2e.py --require-hardware nvenc`.
Substitute `qsv`, `amf` or `vaapi` on the corresponding host.
Repeat with `--s3`. The named encoder must deliver both qualities without
fallback. Those four hardware passes remain open.

## Cycle 78: mix surround on this device

On `64c6912`, a stereo request for the alternate 5.1 AAC track produced six
channels locally. A later default 5.1 track on encrypted MinIO went direct.
The worker now uses the selected track's channel count, or the scanned file
count when there's no track list. Migration 0019 exposes that count without a
rescan. Unknown counts alone don't trigger conversion. Older clients and Cast
keep their previous defaults. Older workers don't show the switch.

Run `python3 -Bu tests/e2e/run_phase7_channels_e2e.py` locally and again with
`--s3`. In Chromium both Watch and Listen kept the two-channel limit through
the AAC to Opus retry. The dashboard reported the mix. FFmpeg decoded 48,000
samples per side with the 880 Hz center signal in both channels. Web Audio
confirmed playback. Switching to the 440 Hz mono track remuxed at 7,426 ms
locally and 7,532 ms on MinIO. A second browser kept direct playback. For
cross-origin direct S3, the test checks advancing time and decoded bytes.

Keyboard selection survived reload. Touch reset kept the current song playing
and restored direct delivery on the next open. A failed preference write warned
the user and kept the change for the tab. Reviewed Settings at 390, 820, 1280
and 1920 px in light and dark. The audio, Listen and native WebKit HLS suites
passed. This doesn't verify a physical surround receiver.

All 33 transcode, 3 database and 32 focused worker tests passed, including a
populated migration, both PostgreSQL modes and `audio_selection_test` with
encrypted MinIO. The mixed stream preserved the video packets when uncapped.
The 160 kbps case converted video too. Cycle 76's Clippy, API regeneration and
pnpm checks passed.

## Cycle 79: don't save a truncated MP4 as a finished replay

On `ac0e67b`, FFmpeg 8.1.2 with `-xerror` exited successfully and closed a
16 s HLS playlist for a 24 s fast-start MP4 cut exactly at packet 161, byte
162,032 of 241,750. Prism kept the replay. It also served `#EXT-X-ENDLIST`
before the final checks finished. Both regressions failed in `lifecycle`.

The worker now withholds that tag until the job passes its completion checks.
For inputs starting with `ftyp`, it rejects a declared `mdat` extending past
the available bytes. After FFmpeg succeeds, it reads at most 256 local box
headers, seeking over payloads. S3 uses the plaintext ranges already in memory,
keeping up to 16 header bytes between reads. A missing header, a size of zero
or a duration mismatch alone isn't proof. Damage within a complete payload and
other containers can still go undetected.

`cargo test --locked -p prism-transcode` passed 35 tests. With managed Postgres
and disposable MinIO, `cargo test --locked -p prism-worker-lib --test remote_transcode_test -- --nocapture`
rejected a seek to 14 s on disk, raw S3 and encrypted S3 when the copy
contained only 559,610 of 840,564 bytes.
Each returned a redacted `transcode_error`, left no scratch files and decoded
the exact 22 s frame of the intact file. The 90 s seeks read 1,588,376 raw and
1,624,374 encrypted bytes of a 16,868,267 byte movie through the first playlist.
All 34 focused worker tests and strict all-target Clippy for the worker, worker
library and transcode crate passed.

`bash tests/e2e/run_phase7_recovery_e2e.sh` passed with external Postgres,
including shutdown, crash cleanup, short writes and idle expiry at 60.24 s.
`python3 -Bu tests/e2e/run_phase7_adaptive_e2e.py` decoded both Cast qualities
and switched 960 → 480 → 960 in Chromium without stalls through 60.017 s.
`python3 -Bu tests/e2e/run_phase7_seek_e2e.py` reached 7.332 s in 0.60 s and
closed all ten single and adaptive jobs.

## Cycle 80: recover when a browser plays only one track

On `30714aa`, Chromium 134 played H.264 High 10 with Opus for 2.010 s
with zero video width and 21,952 decoded audio bytes. VP9 with AAC reached
2.013 s with a 320 px picture and zero decoded audio bytes. Neither reported
a media error. WebKit 18.4 played High 10 with AAC, so rejecting every such
file before playback would have forced a needless conversion.

Watch checks the chosen file after direct playback advances at least 250 ms.
It retries once if the browser drops the picture or soundtrack and supports
a replacement for that codec. Detecting missing AAC requires a decoded byte
counter and a browser that rejects AAC. This does not detect every unsupported
profile. Direct S3 pauses for consent outside Watch Together.

`python3 -Bu tests/e2e/run_phase7_partial_playback_e2e.py` passed six cases.
The local replacements started at file positions 418 ms and 263 ms. Only
the missing picture required a video encode. After a 7.33 s seek at 1.25x
on raw MinIO, the two retries waited for Enter and resumed at 7.853 s and
7.659 s at the same speed. All four decoded red frames and 439 Hz sound,
then closed with HTTP 204. Chromium VP9/Opus and WebKit High 10/AAC each
played both tracks on the first session.

The Phase 7 seek, renewal and audio scripts passed. One earlier audio run
timed out waiting for cleanup after HTTP 403. Two traced runs and two
unchanged repeats passed. `PRISM_P5_ONLY=airplay,s3_fallback,s3_ranges
python3 -Bu tests/e2e/run_phase5_web_e2e.py` measured zero worker media
bytes for direct encrypted Watch and Listen. `pnpm typecheck`, `pnpm test`
and `pnpm build` passed.

## Cycle 81: explain an interrupted conversion

On `8db5ed0`, removing a played segment during a growing remux made Watch say
“This stream ended.” Admin still said **Playing** after the worker deleted the
incomplete output. A published session now retains a short failure reason, not
the job or its files. An authorized HLS request can read that reason after
cleanup. An ordinary stop or idle expiry doesn't count as a conversion failure.

`python3 -Bu tests/e2e/run_phase7_interrupted_e2e.py` reproduced the failure
in Chromium. Watch and Admin agreed on the transcode disk error. The failed
row had no Stop button. Enter retried in the only conversion slot at 7,330 ms
with the same red frame, French captions, 1.25× speed and second track (879 Hz).
The new session replaced the failed row. A different account got 404 and the
viewer got 403 on both links after revocation, without the failure text. Checked
both screens at 390, 820, 1280 and 1920 px in both themes. Native links returned
the same error body, but this doesn't prove native players display it.

`run_phase7_encoder_e2e.py --require-videotoolbox` verified a killed encoder
before the first heartbeat. `bash tests/e2e/run_phase7_recovery_e2e.sh` verified
that a second damaged replay didn't hide or stop the healthy one. The Phase 7
audio script, 35 transcode tests, 52 worker library tests, `dashboard_test`,
13 `launch_and_renew_test` cases with MinIO, focused strict Clippy, API
regeneration, `pnpm typecheck`, `pnpm test` and `pnpm build` passed. A stall
test caught an early session removal before cleanup. After the fix it passed
three repeats and the full transcode suite.

## Cycle 82: recover from copied video above the cap

On `59e01a3` a 353,130 bps WebM averaged less than the Kids profile's 500,000 bps
limit. One copied segment with converted audio reached 1,258,448 bps. The worker
refused it but kept the job and Admin showed **Playing**. Watch retried the
remux fragment four times without explaining the failure in 15 seconds.

`python3 -Bu tests/e2e/run_phase7_bitrate_retry_e2e.py` verified local and raw
MinIO playback with one slot. The worker removed the job before returning HTTP
500. Admin and both authorized playlist URLs retained the reason. A different
profile got 403 without it. Watch (hls.js) opened one fresh conversion after
the remux failed. The worker reapplied the profile limit despite a 900,000 bps
device allowance in the API test. FFmpeg decoded nine replacement fragments per
run. Peaks were 427,444 bps for VP9/AAC and 426,860 bps for VP9/Opus. Chromium
kept the paused red frame at 7,330 ms, French captions and 1.25× speed, then
played the second soundtrack (879 Hz) through the burst. A repeated refusal
required manual retry. Switching back restored direct play and S3 capability.

`cargo test --locked -p prism-transcode` passed 36 tests, including audio-only
cleanup and decoding the lower quality after a high-quality refusal. The worker
library's 52 unit tests, 16 integration tests with MinIO, strict focused Clippy,
repeat API generation, workspace typecheck, tests and build passed. The Phase 7
interrupted, audio, seek, adaptive and partial playback scripts passed. Native
players' handling of the error and failure of both qualities remain unverified.

## Cycle 83: switch quality when one fragment exceeds the limit

On `0f25d69`, hls.js requested the same refused 960 px fragment four times in
ten seconds despite a playable 480 px alternative. The worker also kept the job
when neither quality fit. `python3 -Bu tests/e2e/run_phase7_adaptive_limit_e2e.py`
appends a 600,008 byte `free` box to selected published fragments to reproduce
both failures. These are injected overages, not measured encoder overshoot.

Under a 2,000,000 bps Kids limit, the worker refused the 1,012,916 byte, two-second
fragment at 4 s with HTTP 409. Chromium fetched the matching VP9/Opus alternative
in 10–30 ms without a waiting event or a new session. When both qualities at
14 s exceeded the limit, the worker removed the job before returning a single
HTTP 500. Watch, Admin and both authorized playlist URLs gave the same reason.
Another profile got 403 without details. Keyboard retry kept the paused position
within 120 ms and speed at 1.25×, then played past 16 s with 879 Hz audio.

`cargo test --locked -p prism-transcode` passed 36 tests. FFmpeg decoded the
alternative in both directions for H.264/AAC and VP9/Opus. A fragment on disk
but missing from its playlist did not count as a second overage. The worker's
52 unit tests, focused strict Clippy, workspace typecheck and tests, web build
and the adaptive, bitrate retry and interrupted playback scripts passed. Native
playlist authorization was tested here, not a native player's reaction.

## Cycle 84: recover worker errors in native browser HLS

On `b44664e`, Watch in WebKit reported a decode error when the worker refused
a copied 797,824 bps fragment. The MP4 averaged 227,041 bps, below the Kids
limit of 500,000 bps. After an actual media error, Watch and Listen now check
the same private playlist once for the worker's reason, without a sign-in
header. Stop cancels the lookup. If it stalls for three seconds, the player
uses its original error handling.

`python3 -Bu tests/e2e/run_phase7_native_failure_e2e.py` passed twice in headless
macOS WebKit with MediaSource disabled. With one slot, Watch replaced the failed
remux at 7,330 ms and kept pause, French captions, soundtrack two and 1.25× speed.
FFmpeg decoded nine H.264/AAC fragments per run, peaking at 289,948 and 293,992
bps. WebKit played the 640 px picture past the burst. The audio measured 880 Hz.
After a one-byte truncation of a scratch fragment, Listen showed Admin's disk
error. Play restored 440 Hz audio. A stalled lookup returned to manual retry,
and Stop cancelled another before its deadline. Both Watch jobs and all four
Listen jobs closed.

Web typecheck, 107 web tests, the web and embedded worker builds and the Phase 7
bitrate retry, adaptive limit, interrupted, Listen and native HLS scripts passed.
This verifies the browser's native HLS path, not physical devices or native
switching between adaptive qualities.

## Cycle 85: stop a conversion that grows too large

On `330c9d0` the worker rejected `max_output_mib` with HTTP 422. A 1 MiB
replay budget allowed a running conversion to reach 1,285,661 bytes and
finish at 4,946,432 bytes. The replay budget still applies only to idle
replays. Admin can now set a separate output limit for new conversions.
Blank means unlimited, including on upgrade. The worker samples HLS files
across qualities, including the segment in progress, and checks the first
playable output and final replay. Writes can overshoot between samples.
This doesn't impose an aggregate disk quota.

`python3 -Bu tests/e2e/run_phase7_output_limit_e2e.py` passed twice with the
embedded web worker. Clearing the 2 MiB limit in Admin during playback left
the running job's limit intact. Watch, Admin and both playlist routes agreed
on the failure. Scratch disappeared 3.58 and 3.61 s after the change. Retry
reused the only slot. FFmpeg decoded both VP9/Opus qualities to EOF and
Chromium measured 879 Hz. A 1 MiB limit stopped the first remux segment
before playback. Direct play returned all 9,731,878 original bytes.

`cargo test --locked -p prism-transcode` passed 40 tests, including remote
input shutdown and fast remux completion. Both PostgreSQL modes, 22 focused
worker integration tests with MinIO, 52 worker unit tests, targeted Clippy,
API regeneration, pnpm typecheck, tests and builds passed. The Phase 7 web
and recovery scripts passed, including older clients, reset and cleanup.
Reviewed Admin at 390, 820, 1280 and 1920 px in both themes.

## Cycle 86: run Phase 7 acceptance

`bash tests/e2e/run_phase7_acceptance.sh` runs the Phase 6 chain first,
clearing earlier phase skips and keeping Python assertions on. It stops on
failure. Use `--phase7-only` for local iteration, never for sign-off. The
Phase 7 checks need the Rust and pnpm toolchains, Docker, FFmpeg and ffprobe,
Python Playwright with Chromium and WebKit, and real libmpv. Set
`PRISM_TEST_LIBMPV_PATH` to the absolute library path for a nonstandard
install. On macOS, desktop test binaries also look there for dependencies.
Set `PRISM_TEST_HARDWARE=videotoolbox` to require that encoder on both local
and MinIO inputs. Without a requirement, inspect the reported encoder.

The local Phase 7 run passed the fixture isolation and restart suites,
`pnpm check:api`, 40 transcode tests, the catalog probe, libmpv decode and
macOS window pixels, and 18 browser suite invocations. All six cleanup
audits passed. Both automatic VideoToolbox opens took 383 ms. NVENC, QSV,
VAAPI and AMF exercised software fallback only. The full chain still needs
the TVOS.4 rerun described in Cycle 5.

`perf_probe_test` seeded 21,200 items in 0.9 s and timed 13 endpoints.
After three warmups, p95 over 25 samples was 72.6 ms for Watch Home,
119.8 ms for Listen Home, 35.3 ms for Read Home and 17.0 ms for a search
for `starlight`. These measurements exclude competing scans and playback.

Phases 1 and 2 now check the Rust export and generated TypeScript without
overwriting stale files. With the pair from `330c9d0`, `pnpm check:api`
reported both mismatches and left both files unchanged. Regenerating the
pair in the disposable checkout made the check pass.

## Cycle 87: recover after a direct video decoder failure

WebKit reported VP9 support and read the dimensions of two MP4s, then
raised `MEDIA_ERR_DECODE` before the first picture. Watch stopped on the
local file. For raw S3 it renewed a valid link and failed a second time.
Watch now asks for one conversion with `retry_video_decode` when the
direct player knows the picture width and reports that error. The worker
rechecks access and limits and encodes even if the output codec matches
the input. A soundtrack change keeps the fix. A different version gets a
fresh decision. An older worker returning the original twice leaves a
manual retry, not a loop.

`python3 -Bu tests/e2e/run_phase7_decode_e2e.py` with the acceptance
fixtures: WebKit resumed from 7.330 s on local VP9 Profile 1 and raw MinIO
Profile 3. Both showed the red frame at 7.943 s with two opens and no
renewal. MinIO waited for **Play through worker**. Switching tracks while
paused kept 7.943 s and 1.25× speed. FFmpeg decoded 440 then 880 Hz from
the native playlists. Chromium played Profile 1 directly in one open
(red at 8.076 s, 439 Hz). The partial playback, audio, bitrate retry,
native failure and renewal suites passed, as did 41 transcode and 21
worker integration tests, workspace Clippy, API checks, typecheck, web
and player tests, the embedded worker build and fixture cleanup audits.

## Cycle 88: preserve color when converting HDR to 8-bit HLS

On `9f8b755`, 8-bit H.264 kept the source HDR transfer and BT.2020 tags.
FFmpeg decoded the 100-nit red patch as RGB `[117, 69, 44]` for local HDR10
and `[148, 50, 23]` for HLG on MinIO. Changing the tags alone did not fix
the picture. The full-video path now builds one private 33³ color table per
conversion. It decodes PQ or HLG light levels, converts BT.2020 primaries
to BT.709, compresses highlights and encodes limited-range BT.709. HLG
assumes a 1,000-nit display. The curve is fixed, not scene-dependent.

`python3 -Bu tests/e2e/run_phase7_hdr_e2e.py` with the acceptance fixtures
uses two six-second, lossless 10-bit HEVC charts. After a 1.25 s seek,
software H.264 decoded red as `[181, 1, 0]` and `[189, 2, 0]`. Both 960
and 480 px variants passed the seven gray and three primary checks for
H.264, VP9, signed Cast HLS and Watch with VideoToolbox. WebKit rendered
the gray patches within two code values of a separate SDR reference video.
The single 854 px rendition at a 900 kbps cap and the software retry after
NVENC failed on macOS also passed. The color table was not an HLS asset.
Changing soundtracks or converting AAC to Opus retained all seven original
10-bit gray levels. These are decoded samples, not physical display or Cast
device results. On an HDR display, play each chart on a compatible receiver,
check its PQ or HLG signal indicator, then change audio tracks. Expect the
same HDR signal, distinct gray steps and unmixed primaries. A client that
can decode the original codec may still need SDR even when nothing else
would require video conversion.

The HDR, encoder, adaptive and decode suites passed eight fixture runs.
The 144 core, media and transcode tests, 31 worker integration tests,
workspace Clippy, generated API check and cleanup audits passed.

## Cycle 89: request SDR on one device

On `48f1f2b`, a player advertising HEVC got the same HDR10 file with or
without `requires_sdr: true`. Chromium reported standard dynamic range but
rendered all seven gray steps from VP9 Profile 2 directly. The worker now
converts compatible HDR only on explicit request or when it already needs
to encode video. **Settings → Watch → Convert HDR to SDR** starts off.

With the embedded worker and `mpv_bridge` built as in Cycle 55, run
`python3 -Bu tests/e2e/run_phase7_sdr_e2e.py` in the acceptance fixtures.
Chromium kept the setting after reload. HDR10 on disk and HLG on MinIO
rendered within two gray levels of the SDR reference before and after a
soundtrack change. FFmpeg decoded 440 Hz before the switch and 880 Hz after
it on both sources. The other device and a touch reset both played directly.
Headless libmpv played converted HEVC through native HLS. FFmpeg verified
BT.709 at 960 and 480 px. Screenshots at 390, 820, 1280 and 1920 px in both
themes showed the full setting and explanation. Actual HDR display output
still needs the receiver check in Cycle 88.

Seven end-to-end runs passed across the SDR, HDR and channel suites. The
44 transcode tests, 18 worker integration tests, 290 Vitest tests and four
desktop tests passed, as did strict workspace Clippy, `pnpm check:api`,
`pnpm typecheck`, `pnpm build` and both fixture cleanup audits.

## Cycle 90: keep scanning when a location goes offline

On `f28734b`, a disconnected first folder stopped a three-location scan with HTTP 404.
All three still showed online and a new song in the last folder went unnoticed. A driver
opened before disconnection returned an empty list. Rescan all erased a review suggestion
for a file it couldn't see.

`scanner.rs` now records listing failures without advancing the last successful scan.
The worker and CLI keep scanning other locations. Rescan all uses only files listed in
this run and reports partial results once. `removal_test` preserved the review and ready
state while disconnected and at an empty mount, then reprocessed the restored file.

In the acceptance fixtures, run `build_acceptance_worker`, then `cargo build --locked -p prism-cli --bin prism`
and `python3 -Bu tests/e2e/run_phase7_scan_e2e.py` (also in P7.5). Chromium
and the CLI reported 1 of 3 with the folder and MinIO bucket offline. The new song played.
Touch scans restored both locations. Two more scans found zero new files, the original
IDs stayed stable and all three files played byte for byte. CLI changes reached the open
page. Checked both themes at 390, 820, 1280 and 1920 px, keyboard and touch.

`cargo test --locked -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture`
gave identical results before and after. Each cell is correct / incomplete / Pending / wrong / missing.

| Expected kind | With TMDB | Keyless |
|---|---|---|
| Audiobook | 23 / 0 / 0 / 0 / 0 | 23 / 0 / 0 / 0 / 0 |
| Comic | 4 / 0 / 0 / 3 / 0 | 4 / 0 / 0 / 3 / 0 |
| Ebook | 11 / 1 / 2 / 11 / 0 | 11 / 1 / 2 / 11 / 0 |
| Episode | 78 / 0 / 0 / 0 / 0 | 78 / 0 / 0 / 0 / 0 |
| Extra | 14 / 0 / 0 / 0 / 0 | 14 / 0 / 0 / 0 / 0 |
| Ignore | 21 / 0 / 3 / 0 / 0 | 21 / 0 / 3 / 0 / 0 |
| Movie | 84 / 0 / 0 / 0 / 0 | 78 / 4 / 0 / 2 / 0 |
| Pending | 27 / 0 / 0 / 9 / 0 | 27 / 0 / 0 / 9 / 0 |
| Podcast | 16 / 0 / 0 / 0 / 0 | 16 / 0 / 0 / 0 / 0 |
| Subtitle | 3 / 0 / 0 / 0 / 0 | 3 / 0 / 0 / 0 / 0 |
| Track | 44 / 0 / 2 / 8 / 0 | 44 / 0 / 2 / 8 / 0 |
| All 364 | 325 / 1 / 7 / 31 / 0 | 319 / 5 / 7 / 33 / 0 |

Six storage and 22 worker tests ran with MinIO available. Two additional cloud-only tests
returned early without a disposable synced folder. Strict workspace Clippy, API check,
typecheck, 291 Vitest tests, four desktop tests, builds and cleanup audits passed.

## Cycle 91: preserve matches when a listed file won't open

On `f074262`, Rescan all reported success after three denied S3 reads. A decryption
failure demoted a ready item and erased its review suggestion. An encrypted video's
hash differed from the original. Identification now reads the file before replacing
its match or suggestions and hashes the same plaintext copy used for analysis.

Repeat the Cycle 90 browser and CLI command with MinIO. The proxy allowed listing
but denied GET. The source stayed online. Rescan all made one denied request, reported
1 of 3 unreadable files once and kept the match. A new file stayed in Pending with a
redacted job error. After access returned, the 30 s retry kept its ID and cleared the
error on attempt two. A touch rescan succeeded and all four tracks played byte for byte.

With the MinIO test variables set, `cargo test --locked -p prism-worker-lib --test removal_test
--test s3_ingest_test` covered a vanished local file, a wrong decryption key alongside
a readable track, restored bytes, scratch cleanup and both plaintext hashes on a video
over 33 MiB. In total 26 worker tests and 92 `prism-media` tests passed, as did strict
workspace Clippy and cleanup audits. Both 364-file benchmark runs matched every cell
in the [Cycle 90 table](#cycle-90-keep-scanning-when-a-location-goes-offline) before and after.

## Cycle 92: identify comic issues by their original names

On `0454292`, the local scanner took release notes as part of an untagged issue's title.
On encrypted S3 it used the name of the temporary decrypted copy. The worker now opens that
copy but parses the original name. Embedded metadata still wins. `prism scan --offline`
and `--names-only` both found issue 2 in a ZIP named `.cbr` with `(of 3) (Digital)` after
the number. Only the full scan read the other two issues' embedded subtitles.

With the acceptance worker built, `PRISM_P4_ONLY=comics,offline python3 -Bu tests/e2e/run_phase4_web_e2e.py`
verified page turns, spreads, right-to-left reading and page sync across two Chromium contexts.
Import All uploaded a tagged and an untagged CBZ together. Each opened with one ranged MinIO
GET and zero worker media requests. Offline revocation and restore passed. With MinIO enabled,
`cargo test --locked -p prism-worker-lib --test comics_test --test reidentify_test --test review_tools_test`
verified the encrypted issue's title, series, cover and page bytes, plus manual edits and rescans.
All 95 media tests, `pnpm test`, strict workspace Clippy and cleanup audits passed.

The [Cycle 90 command and table](#cycle-90-keep-scanning-when-a-location-goes-offline) reproduced
the starting counts. Both runs after the fix, including the tighter comic baseline, gave the
following results (correct / incomplete / Pending / wrong / missing):

| Expected kind | With TMDB | Keyless |
|---|---|---|
| Audiobook | 23 / 0 / 0 / 0 / 0 | 23 / 0 / 0 / 0 / 0 |
| Comic | 7 / 0 / 0 / 0 / 0 | 7 / 0 / 0 / 0 / 0 |
| Ebook | 11 / 1 / 2 / 11 / 0 | 11 / 1 / 2 / 11 / 0 |
| Episode | 78 / 0 / 0 / 0 / 0 | 78 / 0 / 0 / 0 / 0 |
| Extra | 14 / 0 / 0 / 0 / 0 | 14 / 0 / 0 / 0 / 0 |
| Ignore | 21 / 0 / 3 / 0 / 0 | 21 / 0 / 3 / 0 / 0 |
| Movie | 84 / 0 / 0 / 0 / 0 | 78 / 4 / 0 / 2 / 0 |
| Pending | 27 / 0 / 0 / 9 / 0 | 27 / 0 / 0 / 9 / 0 |
| Podcast | 16 / 0 / 0 / 0 / 0 | 16 / 0 / 0 / 0 / 0 |
| Subtitle | 3 / 0 / 0 / 0 / 0 | 3 / 0 / 0 / 0 / 0 |
| Track | 44 / 0 / 2 / 8 / 0 | 44 / 0 / 2 / 8 / 0 |
| All 364 | 328 / 1 / 7 / 28 / 0 | 322 / 5 / 7 / 30 / 0 |

## Cycle 93: keep unnamed documents readable without false matches

On `cd5580d`, a scanner timestamp became a matched PDF title. Import All accepted the mock
catalog's unrelated first result for `ebook (2).epub`. The worker, Import All and offline CLI
now use the same filename rules. These names alone don't trigger a catalog search. A title
from the document still wins, including a literal *Book* in PDF metadata.

`cargo test --locked -p prism-worker-lib --test identification_test` verified the untitled
PDF's bytes, a page heading and a manual title, author and stable file ID after **Rescan all**.
With the acceptance worker built, `python3 -Bu tests/e2e/run_phase2_web_e2e.py` uploaded the
unnamed EPUB alongside five other files. Chromium opened its first chapter from one encrypted
MinIO GET with zero worker media requests. The book kept its cover and Pending entry. No file
keys remained in browser storage. The run used 50.2 MiB. `prism scan --offline` recovered both
fixture titles and authors where `--names-only` reported two untitled documents.

All 97 `prism-media` tests, the CLI scan test, strict workspace Clippy, cleanup audits and six
worker tests with MinIO passed (`phase2_listen_read_test`, `online_match_test`, `comics_test`,
`reidentify_test`, `review_tools_test`). Both full benchmark modes reproduced the [Cycle 92
table](#cycle-92-identify-comic-issues-by-their-original-names) before the fix. Only the row for
files expected to need review changed (correct / incomplete / Pending / wrong / missing):

| Expected kind | With TMDB | Keyless |
|---|---|---|
| Pending | 30 / 0 / 0 / 6 / 0 | 30 / 0 / 0 / 6 / 0 |
| All 364 | 331 / 1 / 7 / 25 / 0 | 325 / 5 / 7 / 27 / 0 |

## Cycle 94: confirm an ISBN before naming an untitled book

On `3fcce2f`, a search result with the wrong ISBN gave *My Notes* an unrelated catalog ID.
A hyphenated ISBN became a title. The worker now checks the number locally and requires a
single work listing that exact ISBN. The benchmark recovered *Neuromancer* by William Gibson.
The offline CLI reported the normalized ISBN with `--names-only` and the embedded title and
author without it. The original EPUB compared byte for byte.

With the acceptance worker built, `python3 -Bu tests/e2e/run_phase2_web_e2e.py` uploaded seven
files through Import All. Chromium opened two identical EPUBs uploaded with **Upload anyway**.
Only the ISBN-named copy became *Field Notes* by Robin Lake. Both kept their art. Each used
one direct encrypted MinIO GET and zero worker media bytes. No browser file keys remained.
The run used 50.1 MiB and all 16 originals were unchanged.

All 100 media tests, the CLI scan test and 11 worker tests with MinIO passed. These included
`online_match_test` with mismatched, missing and competing ISBNs, online matching off and on,
and manual edits during search and cover download. Strict workspace Clippy passed. After an
interruption, the idle 103 MiB fixture directory was removed and a fresh run passed cleanup.
The [Cycle 90 command](#cycle-90-keep-scanning-when-a-location-goes-offline) reproduced Cycle 93
before the fix. Both completed runs after it agreed, including the tighter ebook baseline.
Counts are correct / incomplete / Pending / wrong / missing.

| Expected kind | With TMDB | Keyless |
|---|---|---|
| Audiobook | 23 / 0 / 0 / 0 / 0 | 23 / 0 / 0 / 0 / 0 |
| Comic | 7 / 0 / 0 / 0 / 0 | 7 / 0 / 0 / 0 / 0 |
| Ebook | 12 / 1 / 1 / 11 / 0 | 12 / 1 / 1 / 11 / 0 |
| Episode | 78 / 0 / 0 / 0 / 0 | 78 / 0 / 0 / 0 / 0 |
| Extra | 14 / 0 / 0 / 0 / 0 | 14 / 0 / 0 / 0 / 0 |
| Ignore | 21 / 0 / 3 / 0 / 0 | 21 / 0 / 3 / 0 / 0 |
| Movie | 84 / 0 / 0 / 0 / 0 | 78 / 4 / 0 / 2 / 0 |
| Pending | 30 / 0 / 0 / 6 / 0 | 30 / 0 / 0 / 6 / 0 |
| Podcast | 16 / 0 / 0 / 0 / 0 | 16 / 0 / 0 / 0 / 0 |
| Subtitle | 3 / 0 / 0 / 0 / 0 | 3 / 0 / 0 / 0 / 0 |
| Track | 44 / 0 / 2 / 8 / 0 | 44 / 0 / 2 / 8 / 0 |
| All 364 | 332 / 1 / 6 / 25 / 0 | 326 / 5 / 6 / 27 / 0 |

## Cycle 95: keep ebook titles and authors together

On `e37e439`, the scanner included `by Lee Green` in a title. Import All accepted Ada
Lovelace for a file crediting Grace Hopper, then omitted the author on upload. The scanner,
CLI and upload probe now parse the same file name. Import All requires a single exact
match, keeps the selected credit and respects the music and books setting. The offline CLI
read *An Island* by Robin Lake with `--names-only` and the embedded *A Tale of Prism* by
Ada Lovelace without it. The EPUB compared byte for byte.

`python3 -Bu tests/e2e/run_phase2_web_e2e.py` uploaded eight files through Chromium to
encrypted MinIO. Both the automatic and manual choices kept their authors. **Upload anyway**
kept the conflicting book's original credit and cover. Reading it took one direct GET and
zero worker media bytes. No browser file keys remained. The run used 50.2 MiB. All 16
source files kept their original inode, size and modification time.

Passed: 103 media tests, the CLI scan test, 13 worker tests with MinIO, strict workspace
Clippy, `pnpm typecheck`, `pnpm test`, `pnpm build`, `pnpm check:api` and cleanup audits.
The [Cycle 90 command](#cycle-90-keep-scanning-when-a-location-goes-offline) reproduced Cycle 94
before the fix. Both runs after it agreed, including the tighter baseline. Seven wrong and
one incomplete book became correct. No other row changed. Counts are correct / incomplete /
Pending / wrong / missing.

| Expected kind | With TMDB | Keyless |
|---|---|---|
| Audiobook | 23 / 0 / 0 / 0 / 0 | 23 / 0 / 0 / 0 / 0 |
| Comic | 7 / 0 / 0 / 0 / 0 | 7 / 0 / 0 / 0 / 0 |
| Ebook | 20 / 0 / 1 / 4 / 0 | 20 / 0 / 1 / 4 / 0 |
| Episode | 78 / 0 / 0 / 0 / 0 | 78 / 0 / 0 / 0 / 0 |
| Extra | 14 / 0 / 0 / 0 / 0 | 14 / 0 / 0 / 0 / 0 |
| Ignore | 21 / 0 / 3 / 0 / 0 | 21 / 0 / 3 / 0 / 0 |
| Movie | 84 / 0 / 0 / 0 / 0 | 78 / 4 / 0 / 2 / 0 |
| Pending | 30 / 0 / 0 / 6 / 0 | 30 / 0 / 0 / 6 / 0 |
| Podcast | 16 / 0 / 0 / 0 / 0 | 16 / 0 / 0 / 0 / 0 |
| Subtitle | 3 / 0 / 0 / 0 / 0 | 3 / 0 / 0 / 0 / 0 |
| Track | 44 / 0 / 2 / 8 / 0 | 44 / 0 / 2 / 8 / 0 |
| All 364 | 340 / 0 / 6 / 18 / 0 | 334 / 4 / 6 / 20 / 0 |

## Cycle 96: corroborate ambiguous ebook credits

After `87eb7e4`, a filename such as `Alice Brown - Winter Garden.pdf` could be read in
either direction. The ebook name parser now represents that ambiguity instead of silently
choosing an order. Open Library probes both title/author orders and applies a result only
when complete responses corroborate one exact work. Conflicting, incomplete or truncated
responses remain suggestions for Pending review. A confirmed title and author survive
rescans, the internal order-guess marker is cleared after confirmation or manual matching,
and a manual choice remains authoritative.

The focused regression suite passed three tests:
`cargo test --locked -j 3 -p prism-worker-lib --test online_match_test credits:: -- --nocapture`.
The Phase 2 browser flow passed with the disposable acceptance fixture wrapper:
`python3 -Bu tests/e2e/run_phase2_web_e2e.py`. It verified the automatic *Winter Garden*
match, manual *Dune* matching, Upload anyway behavior, direct encrypted-MinIO reads with
zero worker media bytes, and cleanup. The run used 50.2 MiB and left no Docker resources,
processes, test data or working-tree changes from the fixture run.

Both full identification modes passed:
`cargo test --locked -j 3 -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture`.
Counts are correct / incomplete / Pending / wrong / missing.

| Expected kind | With TMDB | Keyless |
|---|---|---|
| Ebook | 22 / 0 / 1 / 2 / 0 | 22 / 0 / 1 / 2 / 0 |
| All 364 | 342 / 0 / 6 / 16 / 0 | 336 / 4 / 6 / 18 / 0 |

The tightened ebook baseline is now 22 correct, 1 Pending and 2 wrong in both modes.
Remaining ebook misses are filename normalization cases; the next identification cycle
targets generic music names and placeholder tags, including `Massive Attack/Mezzanine/04
Inertia Creeps.mp3`.

## Cycle 97: keep generic music recordings reviewable

The music scanner now recognizes generic recording names instead of filing them as real
tracks: `Track 07`, `Recording 12`, `New Recording 3`, `Voice 001`, timestamp-style names such
as `audio_2023-05-01_12-30-45`, and hash-like names. The same rule removes placeholder audio tags
such as `Unknown Artist`, `Unknown Album` and generic track titles while preserving legitimate
`Various Artists`, numeric track and disc metadata. Disc and part folders no longer become artist
or album names, compound track numbers such as `1-01` are parsed, and combined folders such as
`Fleetwood Mac - Rumours (1977)` provide artist, album and year. Trailing upload labels are
removed without discarding meaningful versions such as `(Remix)`.

When a file has no trustworthy audio identity, ingest leaves it as `unclassified_audio` in
Pending rather than creating an `Unknown Artist` single. A filename-derived single or album is
also eligible for online matching when the embedded tags omitted the album, so a catalog release
can replace that guess. Manual and metadata-locked items remain untouched.

The focused regressions passed:

```text
cargo test -p prism-media audio_name::tests --lib
cargo test -p prism-media placeholder_tag_tests --lib
cargo test -p prism-worker-lib ingest::audio::tests --lib
```

The full benchmark also passed in both modes:
`cargo test -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture`.
Counts are correct / incomplete / Pending / wrong / missing:

| Expected kind | With TMDB | Keyless |
|---|---|---|
| Track | 54 / 0 / 0 / 0 / 0 | 54 / 0 / 0 / 0 / 0 |
| All 364 | 358 / 0 / 4 / 2 / 0 | 352 / 4 / 4 / 4 / 0 |

The remaining benchmark failures are unrelated to this cycle: three ebook filename
normalization cases, one ambiguous ebook Pending case, three expected ignored sample files still
appearing in Pending, four keyless movie rows missing years and two keyless movie title
mismatches.

## Cycle 98: normalize slugged and series ebook names

The ebook filename parser now handles common names that previously lost useful identity. A
slugged title with a trailing two-part author credit such as
`the-three-body-problem-cixin-liu.epub` becomes *The Three Body Problem* by Cixin Liu. A
structural series-volume prefix such as `Discworld 01 -` is removed from the catalog title.
Parenthetical multi-author credits are only used for the lead author when the embedded title
agrees with the filename, so `Deep Learning (Goodfellow, Bengio, Courville).pdf` does not mix
the remaining author names into the title or guess against a conflicting embedded book. Copy
markers such as `(1)` remain in displayed titles even though they are ignored when deciding
whether a filename is generic.

The focused ebook regressions passed:

```text
cargo test -p prism-media ebook::name::tests --lib
```

The full identification benchmark passed twice after the change in both modes:
`cargo test -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture`.
Counts are correct / incomplete / Pending / wrong / missing:

| Expected kind | With TMDB | Keyless |
|---|---|---|
| Ebook | 24 / 0 / 1 / 0 / 0 | 24 / 0 / 1 / 0 / 0 |
| Track | 54 / 0 / 0 / 0 / 0 | 54 / 0 / 0 / 0 / 0 |
| All 364 | 360 / 0 / 4 / 0 / 0 | 354 / 4 / 4 / 2 / 0 |

The remaining rows are one intentionally ambiguous `Discworld 01` ebook, three expected
ignored sample video files, four keyless movie rows without years and two keyless movie title
mismatches. The benchmark still reports one queued `group_collections` job, unchanged from the
previous cycle.

## Cycle 99: prefer descriptive movie filenames over abbreviated folders

Prism prefers a longer filename only when both years match and the file starts with the full
multiword folder title or expands a leading acronym and preserves the title suffix. This fixes
folders such as `LOTR Two Towers (2002)` and `Terminator 2 (1991)` when the files spell out
`The Lord of the Rings The Two Towers` and `Terminator 2 Judgment Day`. The folder remains a
search alternative. Tests cover unrelated uppercase and non-Latin names, reordered words,
wrong initials, absent or adjacent years, edition labels and stacked files.

The focused parser regressions passed:

```text
cargo test -p prism-media parser::tests --lib
```

The full identification benchmark passed in both modes:
`cargo test -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture`.
Counts are correct / incomplete / Pending / wrong / missing:

| Expected kind | With TMDB | Keyless |
|---|---|---|
| Audiobook | 23 / 0 / 0 / 0 / 0 | 23 / 0 / 0 / 0 / 0 |
| Comic | 7 / 0 / 0 / 0 / 0 | 7 / 0 / 0 / 0 / 0 |
| Ebook | 24 / 0 / 1 / 0 / 0 | 24 / 0 / 1 / 0 / 0 |
| Episode | 78 / 0 / 0 / 0 / 0 | 78 / 0 / 0 / 0 / 0 |
| Extra | 14 / 0 / 0 / 0 / 0 | 14 / 0 / 0 / 0 / 0 |
| Ignore | 21 / 0 / 3 / 0 / 0 | 21 / 0 / 3 / 0 / 0 |
| Movie | 84 / 0 / 0 / 0 / 0 | 80 / 4 / 0 / 0 / 0 |
| Pending | 36 / 0 / 0 / 0 / 0 | 36 / 0 / 0 / 0 / 0 |
| Podcast | 16 / 0 / 0 / 0 / 0 | 16 / 0 / 0 / 0 / 0 |
| Subtitle | 3 / 0 / 0 / 0 / 0 | 3 / 0 / 0 / 0 / 0 |
| Track | 54 / 0 / 0 / 0 / 0 | 54 / 0 / 0 / 0 / 0 |
| All 364 | 360 / 0 / 4 / 0 / 0 | 356 / 4 / 4 / 0 / 0 |

Compared with Cycle 98, keyless movie wrong answers fell from 2 to 0 and the two corrected rows
became correct. The new baseline allows no wrong answers in either mode. The remaining gaps are four keyless
movie rows without years, one intentionally ambiguous ebook Pending row, three expected ignored
sample video files and one queued `group_collections` job.

## Cycle 100: finish filing a source shared after its first scan

On `437ed9c`, attaching a second library after two files finished left both new entries
Pending. Scanning again found two successful probes and zero outstanding jobs. The scanner
had checked only the shared object's state. It now checks each library's link too. A new
link gets one queued probe even if a running probe already wrote stream details. A later
Scan recovers an interrupted enqueue without duplicating active work. An unreadable EPUB
stays available for review instead of scheduling a new probe on every scan.

`cargo test --locked -p prism-worker-lib --test source_attachment_test` passed 4/4. The
tests hold a live probe mid-write, remove queued work to simulate interruption, check
H.264 details and playback bytes, and preserve the first library's locked title and IDs.
`cargo test --locked -p prism-db --test db_integration` passed 2/2 with embedded restart
and disposable PostgreSQL 16. The Cycle 99 benchmark command produced the same counts in
every row of its table before and after, in both modes, in 48.00 and 55.15 seconds.

With MinIO, 35/35 worker tests passed on rerun across `source_attachment_test`, `removal_test`,
`pending_sidecars_test`, `reidentify_test`, `worker_integration`, `upload_access_test`,
`duplicate_tracks_test`, `multipart_upload_test`, `remote_transcode_test` and
`transcode_settings_test` with two test threads. Both cleanup audits and strict all-target
Clippy for the two crates passed. The first run exposed a separate inconsistency in
`duplicate_tracks_test`: Listen returned an artist with one track but no recent album
during ingestion. Reproduce it with a scan between shelf queries.

## Cycle 101: keep Listen shelves consistent during a scan

On `be768f7`, scanning a tagged MP3 while Listen waited for playlists returned one artist
but zero albums and tracks. The Pending count, media shelf membership and artist counts
now use one read-only PostgreSQL snapshot. The worker releases it before looking up
summary details, progress and playlists. In `music_shelves_test`, a scan now finishes
while the request waits on either playback progress or playlists. The in-flight response
has zero albums, tracks and artists. The next one has one of each and the right parent ID.

`cargo test --locked -p prism-worker-lib --test music_shelves_test --test duplicate_tracks_test`
passed 7/7, including the original profile test. Eight more worker tests, embedded and
external PostgreSQL 16 parity, strict all-target Clippy for `prism-db` and `prism-worker-lib`,
and cleanup audits passed. `phase2_listen_read_test` and `playlists_loudness_test` also
passed with disposable MinIO, exercising their encrypted paths.

`cargo test --locked -p prism-worker-lib --test perf_probe_test -- --ignored --nocapture`
measured 25 warm requests on 21,200 items. Listen home p50/p95 was 213.9/269.8 ms before
and 91.2/96.4 ms after. Watch home also fell from 121.8/165.1 to 63.6/67.3 ms, so the runs
do not isolate a speed improvement from the snapshot change.

## Cycle 102: retry interrupted scans of replaced files

On `02e2e13`, rejecting a probe insert after replacing a movie left the new version
marked as seen. Retrying both overlapping locations queued one probe instead of two.
Replacing the file again raised that count to three. Both local storage and raw MinIO
reproduced the failure. PostgreSQL now records the replacement and schedules its probe
in one statement. A queued probe runs immediately with a fresh retry budget. A running
probe still gets a follow-up. New files keep the direct insert path.

`source_attachment_test` passed 6/6 with disposable MinIO. The two replacement tests
rejected the first job, retried, delayed both queued probes, then replaced the file
again. Exactly two probes processed the latest version. Each library kept its IDs and
returned the new 320×180 dimensions and exact stream bytes. The manual title stayed
locked. Phase 7 acceptance step P7.3a now runs these tests with MinIO.

The Cycle 100 worker suites plus `s3_ingest_test` passed 38/38 with two test threads.
`db_integration` passed 2/2 on embedded and external PostgreSQL 16. Rustfmt, strict
all-target Clippy for core, database and worker library, shell syntax and both cleanup
audits passed. The Cycle 99 identification command took 46.56 s before and 42.61 s
after. Every row matched its table in both modes, with one `group_collections` job
queued at grading.

## Cycle 103: play the streams in the replacement video

On `2728b22`, replacing a PQ-tagged H.264/AAC movie with a silent SDR video left
AAC, HDR10 and a 3,023 ms runtime in the catalog. Playback reported 5,000 ms but
started HLS to convert a nonexistent audio track. Replacing a different cut also
changed the primary movie's seek previews. Successful probes now replace all stream
fields together. Only a primary file with a usable duration updates the item's
runtime and generates its previews. A missing probe leaves the last result alone.

`source_attachment_test` passed 7/7 with MinIO. Both overlapping libraries delivered
the exact five-second replacement directly through local streaming or presigned S3,
with no old audio or HDR tags. The locked title survived. The six-second alternate
cut served its own range and runtime without changing the primary runtime or previews.

The same suite plus `audio_selection_test`, `profiles_collections_test`, `removal_test`,
`reidentify_test`, `s3_ingest_test`, `remote_transcode_test`, `transcode_settings_test`
and `sidecar_subtitles_test` passed 27/27 with two test threads. Strict worker library
Clippy, rustfmt and cleanup audits passed. The Cycle 99 benchmark took 42.61 s before
and 37.82 s after. Every per-kind count matched that table in both modes, with one
`group_collections` job queued at grading in each.

## Cycle 104: recover a published S3 upload after catalog failure

On `1207578`, a database constraint rejected the version update after MinIO had
accepted the file. Four of five new cases failed. A retry returned 409, cancellation
returned 204 and scans claimed the raw or expired object before recovery. A second
upload at the same key and length was already rejected and still is.

New multipart uploads carry a random marker in S3 metadata and the worker's stored
handle. When S3 no longer has the parts, a retry checks the marker, length and ETag.
An authorized retry restored one file and served the original bytes for both raw and
encrypted uploads. Detachment returned 403 until reattachment. Cancellation returned
409 after publication. Expiry kept the name reserved, recovered the key and queued
a rescan in the same transaction. No client regained expired write access.

With disposable MinIO, `multipart_upload_test`, `upload_access_test`, `upload_cleanup_test`,
`source_attachment_test`, `sidecar_subtitles_test`, `s3_ingest_test` and `remote_transcode_test`
passed 32/32 with two test threads. `storage_integration` passed 5/5, including legacy
multipart handles and length mismatch. `db_integration` passed on managed and external
PostgreSQL 16. Strict all-target Clippy for storage, database and worker library,
rustfmt, shell syntax and cleanup audits passed. P7.3a now includes `upload_cleanup_test`.

## Cycle 105: recover a local file after a failed catalog save

On `85508f3`, a constraint rejected the catalog update after three local moves.
A scan claimed all three files before the client could retry. The worker now records
a BLAKE3 digest before the move, checks write access again and reserves the path
against scans. A retry verifies the destination only if the stage is gone.

`upload_access_test` reproduced the failure, then found zero premature entries.
After restart, a retry and an expiry each restored one playable file with the original
bytes. Only the authorized retry applied the manual title. A same-size replacement
survived retry and cancellation unchanged. Revoking the grant after hashing returned
403 without moving the file. A modified stage, wrong checksum, symlink and hard link
could not stand in for the verified file.

The seven worker suites listed in Cycle 104 passed 34/34 with disposable MinIO.
`storage_integration` passed 6/6. `db_integration` and `local_upload_migration_test`
passed 3/3 on managed and external PostgreSQL. Migration 0020 preserved an open
session's ID, handle and offset without assigning a digest. Strict all-target Clippy
for database, storage and worker library, rustfmt and the cleanup audit passed.

## Cycle 106: recover a lost upload confirmation

On `f2fd5e5`, both local and encrypted S3 retries returned 409. Dropping the worker's
successful reply left Import waiting for an upload that was already on disk. The worker
now records the request digest, object and version in the publication transaction.
It stores the selected library's item IDs after filing, including an empty list for an
unmatched subtitle. An authorized retry resumes unfinished filing or returns the stored
result. Concurrent finishes wait for the same upload, not for other files.

`python3 -Bu tests/e2e/run_phase7_web_e2e.py` dropped the first 201 after a two-chunk
upload. The production client repeated only `/complete`. Both requests and results
matched. The two MP4s kept their exact bytes and the second used just two PATCHes.
The seven Cycle 104 worker suites passed 36/36 with MinIO. Tests covered reordered
S3 receipts, stale parts, shared sources and subtitles, concurrent finishes, revocation,
expiry and a database exception after a manual match. Restart preserved a later edit.
`db_integration` and `local_upload_migration_test` passed 3/3 with managed and external
PostgreSQL. Migration 0021 preserved open and completed sessions without guessing receipts.
Workspace typecheck, tests, generated API check, web build, strict all-target Clippy for
database, storage and worker library, changed-file rustfmt and cleanup passed. Workspace
formatting still reports unrelated differences starting in `prism-cli`.

## Cycle 107: resume a dropped upload chunk

On `37fcbc8`, losing the first PATCH reply stopped Import after the worker had saved
5 MiB. In `run_phase7_web_e2e.py`, Chromium now loses that reply and then loses the
next request before it reaches the worker. Both HEADs report 5,242,880. Only the tail
is resent. The worker accepts each chunk once and the saved file matches the original.
An empty subtitle also completes without a PATCH.

`cargo test --locked -p prism-relay --test relay_e2e` sent 5 MiB plus a four-byte
tail through the authenticated relay, checked browser-visible offsets on PATCH and HEAD,
and compared the finished file byte for byte. API tests cover token refresh, revocation,
delayed commits, bad offsets and the retry limit. Workspace typecheck, 321 tests,
generated API check, production web build, strict relay Clippy, changed-file rustfmt
and both cleanup audits passed.

## Cycle 108: stream Import All in bounded parts

On `c801385`, a nine-file batch started nine probes and nine uploads. The browser
read a 10,514,296-byte MP4 in one call before its first PUT. On the same fixture,
the queue peaked at four probes and two uploads, read at most 1 MiB per call and
started the first PUT after 5 MiB. These are per-queue limits, not browser memory
measurements. Raw files use slices. Encrypted uploads pack the PrismCrypt header,
chunks and tags into parts as the browser reads the file.

`run_phase2_web_e2e.py` now uses VP9 and Opus so bundled Chromium can decode the
multipart MP4. With live MinIO it read all 10,707,426 input bytes once, sent two
5 MiB parts and a 224,354-byte tail, advanced the video clock and matched the
decrypted stream's SHA-256 with zero worker media requests. The working set was
60.5 MiB. `run_phase7_web_e2e.py` held two uploads, removed a waiting file and
verified only the three remaining files reached disk. Both cleanup audits passed.
All seven Rust vectors matched at three part sizes. Workspace typecheck, 334 tests,
the generated API check, `prism-crypto` cross-language vectors and web build passed.

## Cycle 109: keep unfinished uploads recoverable during removal

On `78210b9`, removing a source returned 200 and deleting an uploader returned 204
even when the database cascade discarded the only record of a staged file, S3 parts
or a published object's key. Both operations now lock the parent row and return 409
with an upload ID if work remains. If removal wins, reservation returns 404 for a
missing source or 409 for a deleted account and the worker discards the new stage.

`upload_cleanup_test` and `upload_access_test` forced both orders on live workers.
No stage survived the losing reservation. Disabling the uploader immediately denied
resume. Admin cancellation and expiry cleanup allowed deletion without touching
originals. An unrelated source remained removable. `multipart_upload_test` recovered
the published encrypted object byte for byte after a refused removal, even with key
deletion confirmed. These suites plus `users_test`, `removal_test` and
`source_attachment_test` passed 47/47 with managed PostgreSQL and disposable MinIO.
Clippy passed for `prism-db` and `prism-worker-lib` with all targets and warnings
denied. The cleanup audit passed.

## Cycle 110: resume or cancel an interrupted browser upload

On `f04280f`, a lost PATCH reply followed by a failed offset check left only
Remove. Leaving Import lost the queue. Retry now keeps the session, the current
part and the receipts. A paused file occupies one of the two slots. The queue
survives navigation, not a reload, sign-out, profile switch or server change.

In `run_phase7_web_e2e.py`, Chromium left Import and returned, then resumed by
keyboard at byte 5,242,880 without resending the first chunk. Losing both completion
replies and trying to cancel produced 409. Retry returned the original IDs without
another upload. After grant revocation and a 503 on cancellation, the second DELETE
removed the stage without publishing. Switching to Kids aborted an in-flight PATCH
even with the restrictions response held. Sign-out cleared staged files. Checked
the retry row at 390, 820, 1280 and 1920 px in both themes with reduced motion.

`run_phase2_web_e2e.py` interrupted encrypted part signing on MinIO. The same
session requested parts 1, 2, 2, 3 and read the 10,707,426-byte MP4 once. Playback
advanced, decrypted SHA-256 matched and zero media bytes went through the worker.
Both browser suites and cleanup passed, as did `pnpm typecheck`, `pnpm test`
(340 JS tests and four desktop tests), `pnpm build` and `pnpm check:api`.

## Cycle 111: recover a blocked removal in Admin

On `f1db647`, deleting an uploader returned a UUID with no way to identify or
cancel the file in Admin. A refused removal now shows the oldest unfinished
upload for that user or source. Canceling it requires separate confirmation
and never retries removal. Older workers still show their original message.

`run_phase7_web_e2e.py` opened three transfers. Keyboard and touch kept the
first, then canceled it through a 503 and a lost success reply. The second
finished while confirmation was open. Cancellation returned 409 and the
saved bytes survived. Canceling the third left storage attached until a new
removal. Checked both dialogs at 390, 820, 1280 and 1920 px in both themes
with reduced motion. The six worker suites from Cycle 109 passed 47/47 with
managed PostgreSQL and MinIO, including member and Kids denial, expiry and
encrypted publication recovery. Both cleanup audits passed. Scoped Clippy,
`pnpm check:api`, `pnpm typecheck`, `pnpm test` (349 JS and 4 desktop tests)
and `pnpm build` passed.

## Cycle 112: see what's playing on other devices

Two Chromium sign-ins used to show the same truncated user agent and no playback
information even after the first had played 5.16 seconds. Open the account menu and
choose Playing on devices. A separate ID per playback opening keeps simultaneous
plays of the same song distinct. Only active local players appear. Transport and
transfer are still outstanding.

`run_phase7_players_e2e.py` exercised two live clients with a real MP3 and VP9 movie,
pause, seek, resume, stop, page exit and recovery from separate report and list outages.
The second client saw the movie paused at 20 seconds. Checked both themes at 390, 820,
1280 and 1920 px with reduced motion, touch and keyboard dismissal. The Listen suite
saw 4,008 ms on a multi-file book's timeline in part two. The desktop bridge test used
real libmpv and checked the position after a skip. These were host tests, not TV or
physical mobile tests.

All 14 `launch_and_renew_test` cases passed, including refresh, logout, profile switches,
rating, library and attachment changes. The expiry and replay unit test, scoped Clippy,
`pnpm check:api`, `pnpm typecheck`, `pnpm test` (349 JS and four desktop tests), build,
seek suites and cleanup passed. The extra audio recovery run exposed an intermittent
retry stall at 7.33 seconds when the first request skipped segment zero. Fix that next.

## Cycle 113: retry from the requested frame during conversion

At 7.33 seconds the worker started the replacement stream at the 6-second keyframe.
With four segments and no end tag, hls.js treated the relative 1.33-second start as
outside the live window and requested segment one first. Chromium buffered from
12.001 seconds and never decoded the requested frame. The shared HLS adapter now
restores the relative start once if the first growing playlist changed it. Later
playlist refreshes and quality switches leave the playhead alone.

`run_phase7_audio_e2e.py` now serves the first four real segments as a growing EVENT
playlist on retry. Before the fix the first-request assertion failed. Two runs after
the fix requested segment zero, decoded the red frame and French cue at 7.330 seconds
and resumed 879 Hz audio at 1.25× after a second interruption. The seek suite decoded
the paused target in 0.59 s and closed all six remux and four adaptive jobs. The
adaptive suite switched widths 960 → 480 → 960 without a waiting event and ended at
60.017 s. Listen, two-client discovery, `pnpm typecheck`, `pnpm test`, `pnpm build`
and both cleanup audits passed.

## Cycle 114: play an album in disc and track order

Playing a two-song album started track two because its title came first alphabetically.
Listen and car browse now sort by disc (missing means disc one), then track number,
then sort title and ID. Unnumbered tracks follow numbered tracks on the same disc.
Manual playlists keep their entry order.

`cargo test --locked -p prism-worker-lib --test car_test --test summary_enrichment_test`
passed all three cases. The new two-disc fixture returned disc two first before the fix.
Afterward both endpoints agreed on all five positions, including missing numbers. Chromium
started the first tagged MP3 and decoded the second when advancing. Cleanup passed.

## Cycle 115: control another device's player

Playing on devices now drives the remote playback engine. `run_phase7_players_e2e.py`
measured 0.14 and 0.08 s from tap to pause on two local Chromium runs. Keyboard seeks
reached zero and five seconds. Next and Previous decoded 580 and 287 Hz respectively.
Dropping the first Next reply produced the same revision on redelivery and one advance.
With reports offline for eight seconds, Pause expired and did not fire on reconnect.
The second client sought a movie to 15 s by touch and played and paused it without
moving its own song. Inspected the picker at 390, 820, 1280 and 1920 px in both themes.

`run_phase7_listen_e2e.py` sought a paused 1.5× book to 2,500 then 10,000 ms across
files and closed all 14 HLS jobs. The `markers` case in `run_phase7_mpv_e2e.py` saw
8,417 ms after a remote seek to 8,400 ms with real libmpv. The audio recovery suite
kept the 7.330 s frame and French cue. Both player unit tests and 15 worker
`launch_and_renew_test` cases passed, including simultaneous commands, stale revisions,
profile switches and logout. Scoped Clippy, API generation check, TypeScript, JS tests,
build and cleanup passed. Moving playback and physical-device checks remain separate.

## Cycle 116: move a paused Listen queue between devices

The first remote-control implementation stopped the source before the destination
had opened the track, and its queue-transfer retry path could leave the destination
waiting for a source-only stage. Queue moves now use a revisioned offer: the worker
returns the paused queue, current file and absolute position; the destination stages
the full queue and reports readiness while paused; only then does the worker release
the source. The source client no longer expects destination-only state in its release
handler. A denied or unavailable destination leaves the source untouched, while a lost
final confirmation leaves both clients paused rather than risking double playback.

The clean Phase 7 player E2E passed with two live Chromium clients. It covered denied
destination recovery, successful paused queue transfer, exact position preservation,
repeat-all state, next-track behavior and source withdrawal. The corresponding worker
player tests passed 3/3 in `dashboard::players` and 3/3 in
`launch_and_renew_test players::`. `cargo fmt --all`, `pnpm check:api`, `pnpm typecheck`,
the web and worker builds, and `python3 -u tests/e2e/run_phase7_players_e2e.py` passed.
One parallel integration attempt hit an embedded-Postgres startup flake; its serial
rerun passed, so the flake remains an environment observation rather than a product
failure.

## Encoding baseline

At `a431607`, a 24 s `testsrc2` clip (640×360 at 24 fps, sine audio) using the full-video
command at a requested 300,000 bps produced **663,964 bps** in media segments. The command
set `libx264` veryfast to 500k plus stereo AAC at 160k. With a four-second HLS target the
three fMP4 segments lasted 10.417, 10.417 and 3.167 seconds. FFmpeg reported non-monotonic
audio timestamps at both boundaries during decode. Recheck with the same source and measure
the actual segment bytes and timestamps, not the requested encoder rates.

## Cycle 117: keep release samples out of Pending without touching source media

Passive scans now recognize release samples by their `Sample` path component and by normalized
sample-only filenames such as `sample.mkv`, `heat-sample.mkv` and `joker.sample.mkv`, including
generic samples inside TV season folders. The identifier removes only the automatic, unlocked
`unclassified_video` Pending links and orphaned catalog items. It leaves the `source_object`,
source path and underlying bytes intact, so a later scan or manual workflow can still see the
original file.

`cargo test --locked -p prism-worker-lib --test extras_missing_test -- --nocapture` passed 2/2.
The regression covers a Downloads movie sample, a movie-folder sample and a TV season sample;
each source object reached `ready`, had zero `media_files`, was absent from `/api/v1/pending`,
and retained its exact 4 KiB fixture bytes. The full ignored identification benchmark also passed
in both modes: TMDB 363 correct / 0 incomplete / 1 Pending / 0 wrong / 0 missing, and keyless
359 correct / 4 incomplete / 1 Pending / 0 wrong / 0 missing across 364 fixtures. The one
remaining Pending row is the title-only Discworld ebook corroboration case; the four keyless
movie incompletes are expected missing-year metadata. `group_collections` was still queued when
the benchmark scored results.

## Cycle 118: apply complete title-only ebook corroboration

Open Library title searches now carry their completeness through to `judge_books`. A title-only
match is applied only when the provider returned the complete result set, at least one exact-title
work has an author, and every exact-title work shares an author with the first. Incomplete searches,
missing authors and exact-title works by different authors remain suggestions in Pending. ISBN and
known-author behavior is unchanged.

`cargo test --locked -p prism-media metadata_match::tests --lib` passed 12/12, including a complete
single-author title-only match, an incomplete title-only suggestion and conflicting exact-title
authors remaining in Suggestions. The full ignored identification benchmark passed in both modes:
TMDB 364 correct / 0 incomplete / 0 Pending / 0 wrong / 0 missing, and keyless 360 correct /
4 incomplete / 0 Pending / 0 wrong / 0 missing across 364 fixtures. The four keyless movie
incompletes are the existing missing-year metadata cases; `group_collections` was still queued
when the benchmark scored results.

## Cycle 119: recover explicit local movie release years

Video identification now uses a conservative provider-independent signal when a filename and its
folders omit a year. It accepts case-insensitive `year`, `release_year`, `release_date`, and
original-release variants from ffprobe's container tags or the first picture stream. It ignores
`creation_time`, arbitrary dates and out-of-range values, so runtime and title still cannot invent
metadata. The recovered year participates before NFO, explicit-id and keyless name filing, while
an NFO-provided year remains authoritative.

The focused probe regression passed, the existing video identifier tests passed 4/4, and strict
clippy passed for `prism-media` and `prism-worker-lib`:

```text
cargo test -p prism-media probe::tests::embedded_release_year_uses_explicit_release_tags_only --lib
cargo test -p prism-worker-lib --lib identifier::video::tests -- --nocapture
cargo clippy -p prism-media -p prism-worker-lib --all-targets -- -D warnings
```

The full ignored identification benchmark passed with no baseline change. TMDB remained at 364
correct / 0 incomplete / 0 Pending / 0 wrong / 0 missing; keyless remained at 360 correct / 4
incomplete / 0 Pending / 0 wrong / 0 missing across 364 fixtures. `Moon`, `Primer`, `Ratatouille`
and `The Departed` still have no year in their names or explicit release metadata, so they remain
honest incomplete results instead of being guessed. `group_collections` was still queued when
the benchmark scored results.

## Cycle 120: distinguish titled songs from unnamed recordings

Phase 3 stopped at `fingerprint_identify_test`: the scanner treated an embedded song title
like a bare filename, and unclassified recordings lost their voting evidence. An embedded
title now suffices to file a song. Generic recordings stay playable in Pending without a
fictional artist. A descriptive filename alone can get suggestions for review. AcoustID
jobs check the current file's identity tags before lookup, even for a single admin request.

`fingerprint_identify_test` saw one lookup across two backfill jobs and no further lookup
for a new title-only arrival or its explicit analysis. Manual acceptance retained the item ID.
`online_match_test` passed 10/10, including a whole and a truncated title-only book search.
The audio ingest, media fingerprint, duplicate, identification, shelf and review tests passed,
as did strict all-target clippy for `prism-media` and `prism-worker-lib`.

`PRISM_P6_ONLY=review_tools python3 -Bu tests/e2e/run_phase6_web_e2e.py` filed three songs by
group and individual acceptance. The full `run_phase3_web_e2e.py` passed with one mock AcoustID
lookup, 24 unchanged source files and a 74.2 MiB working set. Watch Together peaked at 56 ms
spread, with zero worker media requests for encrypted S3. The cleanup audit passed.

Before and after `identification_bench_test -- --ignored --nocapture`, both modes had zero
unexpected Pending, wrong or missing results. Correct counts in both: audiobook 23, comic 7,
ebook 25, episode 78, extra 14, ignore 24, expected Pending 36, podcast 16, subtitle 3, track 54.
Movies: TMDB 84 correct (364/364 overall); keyless 80 correct and four missing years (360/364).
No other kind had incomplete results. Each music catalog got one additional title search per
mode. One collection grouping job remained queued at scoring. The next rescan regression is
an extra probe after a second library attaches to a source containing a release sample.

## Cycle 121: keep excluded samples out of repeat scans

Removing an automatic Pending link looked like a new attachment on the next scan.
Migration 0022 records the excluded file version per library in the same transaction as
removing the link. Replacing the file or adding a local NFO with a TMDB ID triggers a new
probe. A title alone doesn't. Locked sibling items still serve the original byte range.
The shared upload test also caught `Sample (2010).mkv` being discarded as a numbered clip.
The parser now distinguishes a year from a sample number and preserves non-ASCII titles.

`source_attachment_test` saw one completed probe and zero queued on repeated scans, down
from one queued. After adding a second library, the film and clip each had two completed
probes and none queued, down from one extra job. All 17 parser tests, three database tests
including a populated upgrade, and 49 worker tests passed with disposable Postgres and MinIO.
Worker suites: `source_attachment`, `extras_missing`, `pending_sidecars`, `reidentify`,
`removal`, `remote_transcode`, `upload_access`, `multipart_upload` and `upload_cleanup`
with the `_test` suffix. The cleanup audit and strict all-target clippy for `prism-media`,
`prism-db` and `prism-worker-lib` passed.

`cargo test --locked -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture`
gave identical before and after rows. Both modes got audiobook 23, comic 7, ebook 25, episode 78,
extra 14, ignore 24, expected Pending 36, podcast 16, subtitle 3 and track 54 correct. TMDB got
84 movies correct, 364/364 overall. Keyless got 80 movies correct, 360/364 overall, with four
missing years. No other incomplete results, unexpected Pending, wrong or missing items. One
collection job was queued per mode at the first post-change scoring and none on repeat.
TMDB/keyless took 18/18 s before, 27/36 s after and 51/80 s on repeat. An intermediate run
took 16/18 s. The job counts improved, but these timings don't establish a throughput gain.

## Cycle 122: play converted audio in CarPlay

A Kids profile capped at 128 kbps could not play a 256 kbps MP3 with the app closed.
The native car client rejected the conversion. AVPlayer now opens the scoped playlist
without a bearer header. Waiting for player readiness before seeking fixed a jump to
14.024 s on an 8 s resume. Passing the worker's MIME type to the local reader also fixed
AVFoundation error -11828 on a direct 64 kbps MP3. Progress stays with the original
profile if the companion account changes during refresh.

`python3 -Bu tests/e2e/run_phase7_car_e2e.py` ran three times with a disposable worker,
one conversion slot and muted macOS AVPlayer. After half a second of playback the worker
stored 8,535, 8,537 and 8,514 ms against the full 24 s track. The test rewound to 3.25 s
while paused, sought to 22.5 s, played to the end and checked that replacement, stop,
a simulated playback failure and logout retired the affected links. It also played the
direct track and checked that the retired local reader returned 404.

`swift test --package-path packages/mobile-native/ios/PrismNativeCore` passed 49 tests.
The two live cases require separate fixtures: the car command above and Phase 5 offline
sync. `sh apps/mobile/scripts/build-ios-simulator.sh` built the app without booting a
simulator. Xcode reported CoreSimulator 1171.7.0 instead of 1215.3.0.

Device check still required: sign in on an iPhone with the CarPlay audio entitlement,
close the app and connect to a head unit. Pick a capped song, rewind, skip to the next
song and disconnect. Verify audible output, the full track clock, a zero start for the
next song and no active conversion on the dashboard.

## Cycle 123: play encrypted tracks and vault copies in CarPlay

Both MP3 downloads matched the uploads, but AVPlayer failed with `cannotPlay` on the
first direct stream. The local URL had no extension and served `application/octet-stream`.
Direct playback sessions now include the original file's `content_type`. The phone uses
it for decrypted ranges from S3 and the vault. Missing or unsafe headers fall back to
the old generic type without blocking the request.

`PRISM_P5_ONLY=offline_sync python3 -Bu tests/e2e/run_phase5_web_e2e.py` passed twice.
After a 5 s resume, muted macOS AVPlayer reached 5,548 and 5,503 ms from MinIO and
5,503 and 5,502 ms from the synced copy. Each reader returned the original 64 bytes at
offset 1,024 as `audio/mpeg` and returned 404 after stop. Worker media bytes did not
increase. The sync test resumed 131,072 bytes and removed both files after rule pause.

The MinIO `playback_and_transcode_test`, generated contract check, workspace typecheck
and iOS Simulator build passed. Swift ran 50 standalone tests. The three fixture tests
passed under the sync command and `python3 -Bu tests/e2e/run_phase7_car_e2e.py`.
The fixture audits passed. This did not exercise a head unit or a long pause past expiry.

## Cycle 124: resume encrypted CarPlay audio after a long pause

An 11 s pause with a 10 s MinIO link turned a 64-byte read into HTTP 502. Each local
stream now shares one renewable link across requests. The next read near expiry renews
it with the current companion session. An unexpected 401 or 403 from storage gets one
retry with a changed URL. Renewal must keep the worker, profile, session and decryption
parameters. A synced copy skips the network.

`PRISM_P5_ONLY=offline_sync python3 -Bu tests/e2e/run_phase5_web_e2e.py` passed twice.
The same local URL returned 206 and identical bytes after expiry. Muted macOS AVPlayer
then sought to 22 s and reached 22,330 and 22,337 ms. Worker media bytes stayed flat.
`python3 -Bu tests/e2e/run_phase7_car_e2e.py` saved 8,533 ms on the capped track and
passed rewind, end, stop and logout. Both fixture audits passed.

`swift test --package-path packages/mobile-native/ios/PrismNativeCore` passed 53 tests
including overlapping reads, token rotation, denied renewals, profile changes, object
replacement and bounded retries. The three live tests ran separately above. The iOS
Simulator build passed with the existing CoreSimulator version warning. Raw links and
physical head units were not tested here.

## Cycle 125: play converted audio in Android Auto

With the app closed, the Kotlin client refused the same 256 kbps song that CarPlay
converted for a 128 kbps Kids profile. The car now opens each item before Media3 picks
the decoder. Only ExoPlayer sees the scoped stream URL. The session keeps the original
queue, full duration and file position. Waiting for readiness before correcting the
initial seek fixed a 6,250 ms start that landed at 8,270 ms. The final clock keeps
the worker's 24,033 ms duration instead of reverting to the 24,000 ms browse estimate.

`python3 -Bu tests/e2e/run_phase7_car_e2e.py` ran Media3 with Robolectric API 35
against a disposable worker with one conversion slot. It started at 8 s, rewound to
3.25 s while paused, sought to 22.5 s and checked manual and automatic Next at zero.
The worker saved 6,250 ms after rapid replacements. FFmpeg decoded 32,322 mono samples
at 16 kHz from the scoped init and first fragment. The test checked retired links on
replacement, queue end, stop and logout, then a denied reopen. The fixture audit passed.

`sh apps/mobile/scripts/build-android.sh` built the debug APK and passed 46 standalone
JVM tests. Two separate live runs repeated the Android results. CarPlay saved 8,537 ms
and 8,523 ms on the same capped song.

Hardware check: connect a linked phone to Android Auto with the app closed. Play a
capped song, rewind, advance and disconnect. Check audible playback, the full clock,
the next song starting at zero and an empty conversion list. Robolectric does not
verify phone audio output, the car display or foreground service survival.

The unskipped `bash tests/e2e/run_phase7_acceptance.sh` at `4d1ec87` passed Phases 1–3
and Phase 4 through TVOS.3. TVOS.4 exited 70: Xcode could not find the Apple TV 4K
third-generation 1080p simulator. CoreSimulator was 1171.7.0 and the build requires
1215.3.0. Phase 4 cleaned up 783,136 KiB. The separate Phase 4 web run and audit passed.
Final acceptance still needs a compatible simulator and a full run without skips.

## Cycle 126: first offline sync on Android

Both songs in a fresh playlist failed with "Not enough space". Android measured free
space on a folder it had not created. The JVM tests had supplied a fixed free-space
value. The sync engine now creates the download folder before reading its capacity and
reports a folder failure separately. It still checks space for both copies on each file.
`sh apps/mobile/scripts/build-android.sh` built the debug APK and passed 48 JVM tests,
including first use, an obstructed directory and insufficient space.

`PRISM_P5_ONLY=offline_sync python3 -Bu tests/e2e/run_phase5_web_e2e.py` ran both
native sync engines. Kotlin downloaded two encrypted 30 s MP3s from MinIO, matched
both originals byte for byte and reported two files. A repeat downloaded none.
Pausing the rule cleared the vault and reported zero files. Worker media bytes stayed
flat. `python3 -Bu tests/e2e/run_phase7_car_e2e.py` passed with the shared Android
runner. The cleanup audit passed. WorkManager wakeup on a phone still needs testing:
enable sync on Wi-Fi, close the app and check holdings after the next scheduled run.

The separate `PRISM_SKIP_PHASE4=1 bash tests/e2e/run_phase5_acceptance.sh` run at
`c8b308e` passed, including workspace Clippy, Rust tests, web checks and cleanup.

## Cycle 127: resume encrypted Android Auto audio after a long pause

After an 11 s pause, a 64-byte read through the phone's local URL returned 502 because
the MinIO link expired at 10 s. Android now renews near expiry and retries a storage
401 or 403 once with a changed URL. Overlapping reads share a renewal. The worker,
profile, playback session and decryption parameters must match. Loopback responses
carry the original media type. Synced copies bypass renewal.

`PRISM_P5_ONLY=offline_sync python3 -Bu tests/e2e/run_phase5_web_e2e.py` passed twice.
Both URLs returned 206 and matched the original MP3 bytes after expiry, even with
the synced track's session unavailable. Media3 under Robolectric API 35 prepared at
5 s, sought to 22 s and opened the vault copy at 5 s. Closing both streams gave 404.
Worker media bytes stayed flat. `python3 -Bu tests/e2e/run_phase7_car_e2e.py` passed
with 32,322 decoded samples and 6,250 ms saved on Android. Both audits passed.
`sh apps/mobile/scripts/build-android.sh` built the debug APK and passed 52 standalone
JVM tests. The four live cases ran in the fixtures above. On a phone and head unit,
pause a remote track past link expiry, then seek. Check that playback continues at
the requested time. Repeat with a synced track while disconnected after opening it.

## Cycle 128: repair missing downloads without clearing the vault

Both phone engines reported missing files as held. Dropping one library's entry
could delete a file still needed by another. Both accepted another device's empty
plan. iOS also removed a 3,000-byte copy when the reply omitted `files`.

Sync now checks the device, file rows, unique IDs and total byte count before
removing anything. It retains complete copies of the planned size, keeps shared
objects while referenced and requests fresh authorization for repairs. Failed
repairs don't count toward holdings. File size checks can't detect equal-size damage.

`PRISM_P5_ONLY=offline_sync python3 -Bu tests/e2e/run_phase5_web_e2e.py` passed with
cleanup. The fixture deleted one track and truncated the other to three bytes on
each platform. Both engines restored both originals byte for byte from MinIO and
reported two files. Pausing the rules cleared both vaults and reports. The Swift
engine also resumed 131,072 bytes after interruption. Worker media bytes stayed flat.
`swift test --package-path packages/mobile-native/ios/PrismNativeCore` passed 57
standalone tests. `sh apps/mobile/scripts/build-android.sh` passed 56 and built the
debug APK. Three Swift and four Android tests require the live fixtures. The generic
iOS simulator build passed. These runs did not exercise OS scheduling on phones.

`PRISM_SKIP_PHASE5=1 bash tests/e2e/run_phase6_acceptance.sh` passed independently.
`bash tests/e2e/run_phase7_acceptance.sh --phase7-only` passed through P7.4 with
real libmpv, then reached P7.5 including VideoToolbox and HDR. Listen timed out
waiting 30 s for a playback session on Next after a denied segment. Both audits
passed. The unskipped chain remains blocked at TVOS.4.

## Cycle 129: isolate headless audio and segment failures

During Mac dark wake, Chromium's default audio clock advanced 0.005 s in 1.2 s.
With `--disable-audio-output` it advanced 1.200 s. The Phase 7 media harness uses
that clock in Chromium only. It still measures decoded audio with Web Audio. This
doesn't test speakers. WebKit and the shipping app are unchanged.

Listen sometimes deleted the session before `init.mp4` arrived, so the wrong
request failed. It now reads the init body, checks that both requests belong to
the new session and holds segment zero for each fault. It stops intercepting
requests before the book tests and waits for decoded data after remote seeks.

The song scenario passed 15 consecutive diagnostic runs. On the final code,
`python3 -Bu tests/e2e/run_phase7_listen_e2e.py` passed three times with a clean
audit. Each run retried at 14 s, decoded Next at 879 Hz within 0.12 s of the
track start, crossed book parts twice while paused and closed all 14 jobs.
The separate seek, player controls, output limit, SDR and real mpv checks passed.
WebKit still timed out in partial playback and link renewal. That earlier combined
run also left one process for the audit to reap. Rerun those cases on an awake
host before counting the combined suite as passing.

## Cycle 130: stop a phone sync when its session changes

Both native engines could apply an old plan after logout or a profile change.
Each run now checks the worker, device and account/profile link before changing
holdings, during transfer and around reporting. A token refresh for the same link
can continue. A changed session stops without a retry or a saved result. Logout
and settings changes wait for the vault writer before changing its files.

`swift test --package-path packages/mobile-native/ios/PrismNativeCore` passed 63
standalone tests. `sh apps/mobile/scripts/build-android.sh` passed 62 and built
the debug APK. Three Swift and five Android tests need live fixtures. The generic
iOS simulator build passed. These are not phone or OS wake tests.

`PRISM_P5_ONLY=offline_sync python3 -Bu tests/e2e/run_phase5_web_e2e.py` withdrew
the companion session after 65,536 encrypted bytes on Swift and 361,103 on Android.
Neither published a vault copy or holdings report. Both then synced two exact
originals, repaired missing and truncated files and removed paused downloads.
Swift resumed 131,072 bytes. Android Auto sought to 22 s after link expiry.
Worker media bytes stayed flat. Settings and both cleanup audits passed.

The combined command failed at `CarEncryptedPlaybackLiveTests` with `cannotPlay`.
During dark wake a separate muted AVPlayer playing a local synthetic MP3 without
Prism also stopped at 5 s after seeking, with AVFoundation error -11800 and
underlying error 35. Rerun the command with working audio on an awake Mac.

## Cycle 131: keep refresh and retries with the original sign-in

On `772c7e9`, Chromium received a successful refresh after signing out and signing
in as a second reader. It saved the first reader's credentials over the second's.
The client now retires the old refresh and event connection on sign-out, worker
change or a new login. A profile switch stops old request retries but still saves
the current sign-in's rotated token. A late 401 uses that token instead of rotating
again. Losing the network during refresh no longer wipes offline copies.

`pnpm --dir apps/web test src/lib/store.test.ts` passed 14 cases, including
overlapping refreshes, delayed sign-out, worker changes and interrupted uploads.
All 55 API client tests passed. `python3 -Bu tests/e2e/run_phase7_web_e2e.py`
held a real worker refresh across a 204 logout and a second login. Only the second
reader persisted and remained signed in after reload. Member uploads, admin
recovery, transcoding settings and the fixture audit passed.

## Cycle 132: keep the car on the selected profile

On `5196c26` a delayed main-profile companion response replaced Kids on the phone.
The bridge now starts relinking as soon as the worker confirms a switch, without
waiting for catalog or restrictions queries. Native writes and sign-out run in
order. A stale or unsaved credential gets a logout request on its original worker.
An audio service error no longer skips credential and offline cleanup.

All 18 mobile adapter tests passed. Two audited runs of
`python3 -Bu tests/e2e/run_phase7_web_e2e.py` held the main response and the
Kids restrictions query in Chromium. A Capacitor double received only Kids.
The real worker returned 204 for logout of the delayed credential, then 401 for
that token and 200 for Kids. This does not test a physical phone or car.

## Cycle 133: keep private views inside one login

On `9b1c62e` a visitor saw the previous listener's profile menu, open profile
page and music queue while the worker loaded the visitor's profile. Each sign-in
now gets a fresh query cache and view. Signing out also clears the browser's
media controls. Late book restores and scheduled launch saves stop when the
profile changes. Token rotation keeps the current view.

All 134 web tests passed, including 18 in `src/lib/store.test.ts`. Two audited
runs of `python3 -Bu tests/e2e/run_phase7_web_e2e.py` passed in headless
Chromium. With the visitor's profile requests held, none of the three private
views remained. The second run checked media metadata cleanup and let autosave
run on its own. The original listener signed back in and the synthetic MP3
resumed paused at 2.07 seconds. Audio output was disabled, not the playback clock.

## Cycle 134: keep interrupted progress with its original profile

On `ff89cd6` a queued main-profile write held until after a profile switch
returned 200 and saved 14 seconds on the other profile. The web client now
binds each save and replay to its profile, including entries already on disk.
A switch stops the old replay and prevents late replies from changing the new
view. The worker checks the expected key against the authenticated profile.

`python3 -Bu tests/e2e/run_phase7_web_e2e.py` passed all nine scenarios. The
second profile replayed 6 seconds while the first request was still held.
That request then returned 409. Switching back saved 14 and 22 seconds and
emptied the queue. `PRISM_P6_ONLY=live_sync,offline_replay python3 -Bu
tests/e2e/run_phase6_web_e2e.py` synced in 0.1 seconds and replayed 3,000 ms
with the original timestamp. Chromium had reported `AUDIO_RENDERER_ERROR`
after the offline seek. Both headless suites now disable speaker output.
Cleanup passed. `pnpm test`, `pnpm typecheck`, `pnpm check:api`, the web
build and the worker's `profile_state_test`, `worker_integration` and
`phase2_listen_read_test` passed without an external MinIO fixture.

## Cycle 135: resume raw S3 car audio after link expiry

On `27169d9` both native clients handed the player a single raw S3 link. After
11 seconds with a 10-second lifetime, the next range returned 403. Both clients
now keep one loopback URL, read at most 1 MiB per window and retry a denied
read once with a different link. They reject changes to size or ETag and stop
serving buffered bytes when the track closes.

`python3 -Bu tests/e2e/run_phase7_car_e2e.py --s3` passed against a worker,
managed Postgres and MinIO. Both clients returned exact 64-byte ranges at
offsets 1,024 and 2,500,000 across expiry (206, zero worker media bytes).
After companion logout and another expiry both refused renewal (loopback 502),
then returned 404 after close. AVURLAsset read the 150-second duration and
Media3 prepared at 130 seconds under Robolectric. These checks don't prove sound.

The iOS Simulator and Android debug builds passed. Swift ran 67 standalone
tests and JVM ran 65, with 4 and 6 fixture-only skips respectively. In
`PRISM_P5_ONLY=offline_sync python3 -Bu tests/e2e/run_phase5_web_e2e.py`,
both clients synced and repaired encrypted copies. Android passed the 22-second
seek. The run failed when macOS AVPlayer didn't advance within five seconds
(`cannotPlay`, see Cycle 130). Both cleanup audits passed. Rerun on an awake
Mac. On each head unit with the app closed, pause beyond the link lifetime,
seek far ahead and check continuous audio and zero worker media bytes. Revoke
the companion session and repeat after expiry. The next uncached read must fail.

## Cycle 136: enforce Watch Together access on open sockets

On `54fe710`, switching to Kids exposed the main profile's room for an allowed
PG film. A guest received private chat after losing the library grant. After
logout, sockets opened before and after token rotation could still send chat
and seek to 42 seconds. The worker now checks the active session, exact profile,
membership, library and rating before delivering room data or accepting commands.
Leaving and immediately rejoining cannot revive the old connection. Deleting the
host profile transfers control or closes the room even after the worker unloads it.

- `cargo test -p prism-worker-lib --test watch_party_access_test` passed all
  seven cases, including idle expiry, account disablement and tighter ratings.
  The events, profile state, profiles/collections and three-member socket tests,
  12 room engine tests and focused Clippy passed. `prism-db`'s `db_integration`
  passed on managed Postgres through restart and external Postgres 16.
- `python3 -Bu tests/e2e/run_phase3_web_e2e.py` passed. Three Chromium clients
  waited 3.2 s for the throttled member. Maximum spread was 44 ms locally and
  46 ms on encrypted MinIO, with zero worker media requests for the latter.
  All 24 source files stayed unchanged. The working set was 74.1 MiB and the
  cleanup audit passed. The first run stalled at 1.2 s. A standalone WebM also
  stalled after a seek until Chromium used `--disable-audio-output`, as in
  Phases 6 and 7. This tests the playback clock and frames, not speaker output.

## Cycle 137: recover Watch Together after a lost connection

On `626c31b`, a guest kept playing at 32.258 s after the room socket dropped.
The client kept private room details and the worker reused readiness after the
member's last connection closed. The client now pauses, resets speed and drops
the old room state on disconnect or 12 seconds of silence. Each reconnect waits
for a fresh welcome. A failed handshake triggers an authenticated room lookup
so a closed room or denied profile stops retries. A late source load no longer
resets a paused room to zero.

- `python3 -Bu tests/e2e/run_phase3_web_e2e.py` passed against the embedded web
  build. Three Chromium clients waited 3.2 s for the throttled member and stayed
  within 98 ms locally. The returning guest caught a missed pause and seek to
  12 s. After a silent link and no room version change, spread peaked at 72 ms.
  Closing the room stopped both connected and disconnected guests. A delayed
  encrypted MinIO stream restored the paused frame at 8 s. Maximum spread was
  70 ms on MinIO with zero worker media requests. All 24 originals were unchanged,
  the working set was 74.1 MiB and cleanup passed. An earlier run stalled at
  1.249 s on all clients. The trace rerun and final build passed without changing
  the 300 ms limit. Native network and lock-screen checks remain open.
- `cargo test -p prism-worker-lib --lib watch_party` passed 13 engine tests.
  `watch_party_access_test` and `watch_party_test` passed all eight cases, with
  simulated spread at most 36.5 ms. Focused Clippy, `pnpm typecheck`, `pnpm test`
  (385 TypeScript tests plus desktop tests), `pnpm build` and `pnpm check:api`
  passed. The desktop build with debug info disabled failed loading a stripped
  SQLx macro on macOS. The normal build passed without a repository change.

## Cycle 138: respect room permissions on browser media keys

On `6203856`, a guest's Media Session handlers moved a paused video from 6.024 s
to 62 s and started it while the host-only room stayed paused. The handlers now
ask the sync controller to act on the room clock. It checks the current host
and mode for each command. Disconnected and closed rooms clear Now Playing and
ignore commands. Leaving the room restores solo controls.

- `python3 -Bu tests/e2e/run_phase3_web_e2e.py` invoked Chromium's registered
  handlers. Three clients followed host commands and then a guest's absolute and
  relative seeks, play and stop in open mode. Maximum spread was 58 ms locally,
  76 ms after reconnect and 37 ms on encrypted MinIO, including a 1.24 s stall.
  The worker got zero encrypted movie requests. All 24 originals were unchanged.
- `pnpm typecheck`, `pnpm test` (388 TypeScript and four desktop tests) and
  `pnpm build` passed. The Phase 5 AirPlay test initially stalled at startup
  with a Chromium audio device error. As in Phase 3, `--disable-audio-output`
  keeps the headless clock independent of speakers. The simulated WebKit route
  passed track change, revocation and local handback at 9.1 s. These tests do
  not cover physical keys, receivers or native video lock screens.
- `python3 -Bu tests/e2e/run_phase5_web_e2e.py` stopped in `offline_sync` at
  `CarEncryptedPlaybackLiveTests.testEncryptedTrackAndVaultCopy` (`cannotPlay`,
  see Cycle 130). Cast, Android sync and both vault repairs passed. Running
  `PRISM_P5_ONLY=airplay,mpv_sidecars,ux_fixes,search_and_trickplay,up_next_and_audiobook_prefs,s3_fallback,s3_ranges`
  with the same command passed the remaining sections. Cleanup audits passed.

## Cycle 139: save room access changes before notifying members

On `b48c9d0`, a Postgres trigger rejected room updates. End returned HTTP 200
but the invite still worked. Host departure removed the host without saving a
successor. Sockets received a permission change that the worker could not save.
The worker now commits each access change before replacing the live state.
Leaving and passing control or closing the empty room share one transaction.
Playback snapshots no longer write back host or permission changes.

- `cargo test -p prism-worker-lib --test watch_party_access_test --test watch_party_test --test profiles_collections_test`
  passed 12 tests. Failed changes kept both members and chat connected. Retries
  closed the invite or restored the new host and mode after reloading the room.
  The previous host got 403. All 13 room unit tests and focused Clippy passed.
- `cargo test -p prism-db --test db_integration` passed on managed and external
  Postgres, including rollback on invalid succession and repeat closure.
- `python3 -Bu tests/e2e/run_phase3_web_e2e.py` passed. Maximum spread was 57 ms
  locally, 55 ms after reconnect and 26 ms on encrypted MinIO. The worker got
  zero encrypted movie requests. All 24 originals were unchanged. Cleanup passed.
  The player still needs to wait for confirmation before switching to solo.

## Cycle 140: wait for the worker before leaving Watch Together

On `d896596`, the player returned to solo even when End failed. A failed
control change also left an error after a successful retry. The panel now
waits for the exit response, blocks duplicate requests and offers a retry
after failure. A confirmed permission change clears its own error.

- `python3 -Bu tests/e2e/run_phase3_web_e2e.py` held both requests and returned
  HTTP 503. Chat drafts, seek input and playback survived. Retrying End with
  Enter closed the sockets before the HTTP response. Media keys stayed locked
  until confirmation. Retrying Leave paused the guest without stopping the host.
  Maximum spread was 62 ms locally, 74 ms after reconnect and 60 ms on encrypted
  MinIO. The worker got zero encrypted movie requests. All 24 originals matched.
- The light page had white fields with white text over the dark player. Both
  fields now measure 17.7:1 in either theme. Reviewed reduced-motion screenshots
  at 390, 820, 1280 and 1920 px. At 390 × 640 the panel scrolls independently
  and keeps the video visible while retrying.
- `pnpm typecheck`, `pnpm test` (389 TypeScript and four desktop tests),
  `pnpm build` and `pnpm check:api` passed. The Phase 7 audio and real libmpv
  browser suites passed with the shared contrast check. Cleanup audits passed.

## Cycle 141: pause local music when a video opens

On `a5fec59` the audio element kept playing behind Watch. A queued Next could
also change the song after video took control. Listen now pauses in place,
withdraws its player entry and releases its controls. Closing Watch returns
the paused queue. Stopping clears Now Playing. Mobile commands expire with
the profile, even before the native listener finishes detaching.

- `run_phase7_players_e2e.py` heard 290 Hz again from the same source after
  returning at 32.194 s. A queued Next and a cancelled video start with a late
  HTTP 503 left it paused. Next then played 580 Hz from the beginning. A late
  song load stayed silent and Audio only continued the 400 Hz movie at 9.041 s.
- The Phase 7 Listen and web suites passed. The Capacitor double rejected an
  old queue after switching to Kids and had no listener after logout. The
  Phase 5 AirPlay double kept its original wireless link during Watch.
- Phase 3's three browsers stayed within 56 ms locally, 86 ms after reconnect
  and 58 ms on encrypted MinIO, with zero worker movie requests on that path.
  All 24 source files were unchanged. The first mpv run tried only default
  paths. With `PRISM_TEST_LIBMPV_PATH` exported, all seven real headless mpv
  cases passed. Physical receivers and OS key delivery still need testing.
- `pnpm typecheck`, `pnpm test` (391 TypeScript and four desktop tests),
  `pnpm build`, `pnpm check:api`, strict all-target desktop Clippy and the
  cleanup audits passed. Edited Rust files passed rustfmt. Crate-wide format
  checking also reported existing differences in `daemon.rs` and `desktop_smoke.rs`.

## Cycle 142: route desktop media keys to the foreground player

On `9e7454d`, Tauri sent debug strings that no player consumed. Toggle left
music playing. Even after wiring the buttons, seeking a paused song left the
old time in Now Playing. The desktop app now registers controls with the main
window, sends typed commands and publishes the current player's clock.

- The Phase 7 player test used a Tauri double. A paused seek to 12.25 s and
  a 2.25 s rewind reported 10 s. Video took over and sought to 14.25 s.
  Next left the hidden queue untouched. Back in Listen, Next and Previous
  decoded 580 Hz and 290 Hz. Stop cleared the player and its metadata.
- All seven headless libmpv flows passed. Simulated keys sought to 1500 ms
  and 1000 ms while paused, resumed and paused again. The Phase 5 AirPlay
  double kept its wireless link. Physical keys and Windows still need testing.
- The desktop command test covered missing browser Media Session support,
  room control routing, reconnect and teardown. Phase 3 browser playback
  stayed within 52 ms locally, 86 ms after reconnect and 24 ms on encrypted
  MinIO. The worker received zero encrypted movie requests. All 24 originals
  were unchanged.
- `pnpm typecheck`, `pnpm test` (392 TypeScript and five desktop tests),
  `pnpm build`, `pnpm check:api`, strict desktop Clippy, rustfmt on edited
  Rust files and cleanup audits passed.

## Cycle 143: respect the selected soundtrack's layout

On `a5e0cd9`, removing only the numeric channel count from a scanned 5.1
track caused a stereo request to deliver six channels locally and to bypass
mixing on encrypted S3. Scans and playback now use a positive count first,
then the same track's standard FFmpeg layout. A missing count and unknown
layout still permit direct playback. Existing probes need no rescan.

- All three `audio_selection_test` cases passed with MinIO. The local
  alternate and the later S3 default produced stereo with the 880 Hz
  center tone and unchanged H.264 packet hashes. Removing both fields
  restored direct encrypted playback. Phase 7 now runs this suite with MinIO.
- `run_phase7_channels_e2e.py` passed locally and with `--s3`. Watch and
  Listen decoded 880 Hz on both sides. Switching to the 440 Hz track kept
  the position at 7415 and 7420 ms. A second device kept direct playback.
- All 157 media and transcode tests passed. The macOS loader rejected
  a stripped SQLx macro during Clippy. With stripping disabled for that
  macro, strict all-target Clippy passed for media, transcode and the worker
  library. Edited Rust files passed rustfmt and fixture cleanup passed.

## Cycle 144: play native HLS over a linked relay

On `a70d4d2`, a linked player could open a conversion but the relay returned
403 for the first native playlist. The worker now syncs hashes for active,
relay-opened conversions before returning the playback response and when
access changes. Relay tokens and playback grants belong to one connection.
The worker still validates each request.

- `run_phase7_relay_e2e.py` used separate worker and relay binaries. The
  receiver counted 347,670 bytes across the playlist, init and first segment.
  The worker reported the same increase in total and relayed traffic.
  FFmpeg decoded the selected 440 Hz after token refresh and reconnect.
  Native WebKit played 320 px video. The prior relay token failed after
  reconnect. Direct-only links, mismatched sessions, unrelated assets and
  attempts to control playback without relay authentication were denied.
  Stop, profile changes and logout ended access.
- `run_phase7_native_hls_e2e.py` passed both direct WebKit flows. A paused
  soundtrack switch kept 30.327 s at 1.25×. All ten jobs closed with one slot.
  All 16 launch and renewal tests passed with MinIO, as did the relay upload
  and revocation test, both PostgreSQL modes, strict all-target Clippy on the
  four affected crates, rustfmt on edited files, API checks and cleanup.
  The relay test linked the device explicitly. Automatic fallback in the
  shared app and physical receivers remain separate checks.

## Cycle 145: use the signed-in device's relay for Watch

On `bd8fb23`, the shared app discarded the linkage issued at login. Refusing
the direct playback request left the relay idle. The app now links in memory
for the current sign-in. Browser HLS over the relay uses the conversion's
private URL. Simultaneous requests share a challenge. Relay authentication
failure leaves the worker session and offline vault intact.

- `run_phase7_relay_e2e.py` signed in directly and selected a profile capped
  at 320 kbps. After the direct request failed, WebKit and Chromium each
  authenticated once and played 320 px video. Replacing the tunnel required
  one new handshake per client. WebKit released its conversion and Chromium
  released both jobs including the codec retry. Hls.js segment requests
  carried neither account nor relay headers.
- The store tests caught two handshakes for concurrent requests and a vault
  cleanup after relay rejection. Both now pass, including a delayed response
  after another login. No linkage key or relay token entered local storage.
  Cold starts still need a fresh direct sign-in to regain relay access.
- The player and web suites passed. The first renewal run lacked the test
  libmpv path. With that path set, all five renewal cases passed. Real mpv
  kept the soundtrack and subtitles at 7333 ms and recovered from revoked
  access after fresh authorization at 19042 ms.
- `pnpm typecheck`, `pnpm test` (395 TypeScript and five desktop tests),
  `pnpm build`, `pnpm check:api` and cleanup audits passed.

## Cycle 146: encrypted Listen through a relay during background analysis

Two runs stopped playing correctly but the worker continued measuring loudness
until the harness killed it after 15 seconds. Both cleanup audits detected and
removed the leftover managed database process. The worker now requeues interrupted
loudness jobs. The decoder checks for cancellation between packets and releases
its private analysis copy. Shutdown took 127 ms in the repeat measurement.

- A real Chromium import and relay fallback played a 10,241,790-byte encrypted
  song at 480 Hz after 4,195,328 bytes. A sample across a chunk boundary matched
  the original. A paused seek to 280.5 s after expiry renewed once and played
  480 Hz again. Stop retired the local URL with HTTP 410.
- The session and renewal request and response bodies totaled 2,358 bytes.
  MinIO served 5,440,816 bytes in 12 browser ranges, each under 1 MiB.
  The browser made no worker or relay media requests. Dashboard traffic,
  library and relay byte counts stayed flat. Import and background analysis
  are separate from the playback measurements.
- `playlists_loudness_test` with MinIO found the interrupted job queued with
  zero attempts and no measurement in PostgreSQL. Restarting completed it
  once within 0.5 LU of the reference. The relay and Listen suites, 156 media
  and worker unit tests, strict Clippy for both crates, formatting, API checks
  and cleanup passed. No private analysis files remained.

## Cycle 147: stop on denied renewal through a linked relay

Revoking a listener's library access on `de38e7d` produced two denied renewal
requests and four successful relay handshakes including the initial one.
The local media URL still answered HEAD with 200. The relay now marks only
requests it rejected before forwarding. The client retries those once with
fresh relay authentication and passes worker refusals to the player immediately.

- Chromium played an encrypted song and a 640 px encrypted movie as separate
  members. After removal and expiry, each uncached range produced one worker
  403, no further relay handshake and no new MinIO read. Both players stopped
  and the local URL returned 410. Restoring access and explicitly retrying
  opened a new session. The old URL still returned 410.
- WebKit and Chromium each reauthenticated once when the tunnel was replaced.
  The Rust relay test, strict relay Clippy, formatting, 402 TypeScript and five
  desktop tests, type checks, builds and API checks passed.
- Phase 5 direct S3 ranges still decoded a first frame in 1.682 s, renewed
  once on a 68.25 s seek in 47 ms and cancelled a held read. Denied or
  corrupt media never switched to the worker. Cleanup audits passed.

## Cycle 148: lost replies after a direct write

On `87761bb`, dropping a direct reply after the worker committed a playlist
created two copies from one click. Dropping a refresh reply made the client
send the spent token through the relay, immediately revoking that device.

- The API client now requires explicit fallback for POST and PATCH. A lost
  reply in the playlist dialog tells the user to check the refreshed list.
  Chromium opened the one saved playlist over the relay, then created another
  intentionally. Neither the original write nor the refresh was resent.
- The worker accepted the rotated session with HTTP 200 instead of 401.
  Only the test harness saw the lost response. If that response contained
  the new credentials the app may need a fresh sign-in. Single-use rotation
  and replay revocation are unchanged.
- Phase 7 relay and web passed, including upload recovery and revoked
  sessions. Type checks, 405 TypeScript and five desktop tests, builds, API
  checks and cleanup passed.
- Playback opens still fall back. Test a lost reply after a conversion starts
  with one slot, including cleanup and the private HLS link.

## Cycle 149: recover a conversion after a lost reply

On `37eaba6`, WebKit lost the direct reply after the worker started FFmpeg.
The relay retry returned a different conversion. A linked client now sends
one request ID for both attempts. The worker serializes matching opens for
that sign-in and remembers the published conversion for a minute.

- With one slot, WebKit kept the session ID and original start, played a
  320 px picture, recovered the tunnel and stopped one job. The replacement
  private link worked. The first link failed on both the worker and relay.
- At a 320 kbps cap FFmpeg decoded 440 Hz at the original 4,000 ms start.
  Changed audio, bitrate and position were refused, as were direct
  duplicates, repeated recovery and a stopped job. A second sign-in using
  the same request ID received its own conversion.
- Worker tests covered concurrent arrival, expiry and abandoned opens.
  Strict worker and transcode Clippy, 120 Rust tests including MinIO,
  406 TypeScript and five desktop tests, builds, type and API checks,
  Phase 7 relay, native HLS, players and cleanup passed.

## Cycle 150: stream large files through a linked relay

On `beba6db` a linked GET returned HTTP 200 and zero bytes for a
58,091,691-byte movie. The worker read the file into memory and discarded
the body when it exceeded the 32 MiB tunnel limit.

- The relay pulls up to 1 MiB at a time as the client reads. Each request
  goes back through worker access checks. HEAD sends the length without
  reading file data. A failed read interrupts the transfer. Other oversized
  responses now fail explicitly.
- A full GET, a 33 MiB range, a suffix and a far seek matched 94,048,903
  source bytes in total. The dashboard agreed. The first block arrived
  after 1 MiB and cancellation stopped reads at 2 MiB. Sign-out interrupted
  a second transfer. The original file was unchanged.
- Strict Clippy, relay tests including cancellation, worker library and
  dashboard tests, API regeneration and drift check, the full Phase 7
  relay suite and cleanup passed. This test used both authentication
  headers. HTML media elements need a scoped link.

## Cycle 151: play and read worker files over the relay

On `c47637c`, after Watch switched to the relay, Chromium sent the worker
account token in the media URL and received HTTP 403. A relay session now
issues a private file link. The relay accepts GET and HEAD for that link
without account headers. Each read checks the original sign-in, profile,
file attachment, library grant, rating and bitrate on the worker.

- Chromium played a local movie and a song and sought to 35 seconds in each.
  Video frames advanced and Listen measured 287 Hz from a 290 Hz fixture.
  The media requests carried no account token or relay header. A changed
  session ID or token, query string, DELETE or direct worker read failed.
- Switching profiles and back did not restore a withdrawn link. Removing
  a member's library access denied the next read. Restoring access allowed
  it until sign-out. EPUB, PDF and CBZ each reached chapter or page two.
  Two image requests still returned 403 in the reader test. Check covers next.
- Type checks, 407 TypeScript and five desktop tests, builds, API checks,
  strict Clippy, worker, relay, dashboard, MinIO launch and playback tests,
  the Phase 7 relay suite and cleanup passed.

## Cycle 152: cover art after relay fallback

The Read shelf sent two unauthenticated image requests to the linked relay.
Both the cover and the color sampler got 403. In-app artwork now shares a
temporary URL per image within the current view. Prism sends credentials in
headers and releases the URL when the last consumer leaves.

- Chromium decoded the comic cover and set the card accent from one 200
  response with no query string. After switching to Watch, the old URL no
  longer worked. EPUB, PDF and CBZ all reached chapter or page two.
- Type checks, 410 TypeScript and five desktop tests, builds, API checks,
  Phase 6 UI fixes, Phase 7 web and relay suites and cleanup passed.
  OS media controls use a separate artwork path and remain unverified.

## Cycle 153: linked subtitles in Watch

Chromium blocked a cross-origin subtitle URL before it reached the relay.
Watch now requests the selected track through the signed-in client and
attaches a temporary WebVTT URL. Changing profiles or closing the player
discards late downloads.

- At 7.330 s Chromium showed the English SRT cue, then the worker denied
  French WebVTT after library access was removed. Restoring access and
  selecting French again showed the right cue at the same paused frame.
  Both URLs stopped working on close. No request carried a query token.
- WebKit showed French at 7.330 s after a lost conversion reply. Ten
  direct native HLS conversions shared one slot in the timeline test.
  Bitrate recovery and MinIO renewal preserved the selected captions.
- Type checks, 412 TypeScript and five desktop tests, builds, API checks,
  Watch audio, linked captions, native HLS, bitrate retry, renewal and
  cleanup passed. Test the desktop mpv path separately.

## Cycle 154: native subtitles through a linked relay

On `568d3ae`, libmpv played a movie but listed zero subtitles. The old
subtitle URL included an account token and could not authenticate to the
relay. A linked playback now issues a separate private subtitle link. The
worker checks the opening sign-in, profile, library, item, file role and
conversion lifetime. Direct worker playback keeps its existing URL format.

- Real headless libmpv loaded three tracks for a local file, capped HLS
  and direct MinIO. It selected Spanish ASS and French WebVTT. English SRT
  arrived as WebVTT and the ASS file retained its italic overrides. This
  test checks track loading and selection. Packaged rendering remains open.
- The relay refused swapped media and subtitle keys, changed sessions,
  query strings and DELETE. A movie file ID failed on the subtitle route.
  Removing a member's access denied the next read. Changing profiles,
  stopping HLS or signing out withdrew access. A recovered conversion
  also served subtitles after its direct reply was lost.
- Type checks, 413 TypeScript and five desktop tests, builds, API checks,
  strict Clippy, relay, worker, dashboard, MinIO sidecar, launch and playback
  tests, the Phase 7 relay and mpv suites and cleanup passed.

## Cycle 155: keep a signed-in device linked on restart

Reloading the app on `d9ff43d` lost the relay key. When the direct worker
API was unreachable the app made zero relay handshakes. It now saves the
key for that server, worker, account, relay and sign-in. Login, logout and
settings changes wake the worker's publisher to close the gap before its
next periodic sync.

- With the web app available and direct API requests refused, Chromium
  and WebKit each opened Watch through one relay handshake and played a
  320 px video. Chromium needed one HLS retry for MP4. Requesting the file
  with CORS exposed the decoder error that used to prevent this retry.
- After a real worker refresh the encrypted record changed. Chromium
  reopened the WebM directly through the relay. Sign-out removed the
  record, revoked the session and prevented another handshake on reload.
- A mobile adapter double covered account and device isolation, storage
  failure and a late write during account change. Physical key storage
  and packaged app restarts still need device checks.
- Type checks, 416 TypeScript and five desktop tests, builds, API checks,
  strict worker and relay Clippy, 58 worker tests, relay integration, Phase 7
  relay, web, audio, native HLS and bitrate retries passed. The 500 kbps
  replacement peaked at 426,860 bps on both local and MinIO playback after
  the browser retried. Cleanup found no leftover resources.

## Cycle 156: stop the worker during an online lookup

Phase 6 sync and episode playback passed but two cleanup audits caught
the managed PostgreSQL process still running. A diagnostic run found one
metadata job waiting for a provider. The harness killed the worker after
15 seconds. The cleanup checks removed the isolated processes.

- The worker now interrupts its online job queue on shutdown and requeues
  the active lookup. The same Phase 6 worker exited normally in 90 ms.
- A local provider held a search open, then in a separate run held the
  cover download. Shutdown took 88 ms and 79 ms respectively. Both times
  the database showed the job queued with zero attempts. Restart finished
  the job in one attempt, with one book and its cover.
- Phase 6 live sync and multi-episode checks passed with the original
  cleanup audit. Worker unit tests, 11 catalog tests, activity, audiobook,
  podcast and lyrics tests and strict worker Clippy passed.

## Cycle 157: remember the soundtrack language for each series

On `c60af6f`, Chromium played the chosen French track at 879 Hz and Up Next
switched back to English at 439 Hz. The worker now matches the profile's
choice against the current episode's stream tags before choosing how to
play the file. An explicit stream selection takes precedence. The preference
uses the existing per-item table and a new nullable column.

- French moved from stream 2 to 3 and its tag changed from `fra` to `fre`.
  The browser played the French tone on both. A second browser heard English
  on an episode without French, then French on a file where it was the default.
  Both played directly. Reopening the alternate track used HLS.
- A separate profile played English and rejected the previous profile's
  delayed write with 409. A member's preference was private. Removing library
  access blocked reads and writes. Choosing English in headless libmpv
  changed the next episode opened by a fresh browser.
- Generated API checks, type checks, 416 TypeScript and five desktop tests,
  builds, strict Clippy, profile state, item preferences and audio selection
  with MinIO passed. Phase 7 audio passed. Series, Phase 6 live sync,
  multi-episode playback and cleanup passed after the shutdown fix. Next check captions
  across episodes and an explicit Off choice.

## Cycle 158: remember captions for each series

On `7062bb7`, choosing French in Chromium showed the French cue, but Up Next
reverted to English. The worker now stores a subtitle language or an explicit
Off alongside the profile’s soundtrack preference. Opening an episode leaves
the saved choice alone. A new nullable column preserves existing preferences.

- At 7.33 seconds, Chromium showed the French cue on both episodes. A file
  without French used English. Headless libmpv then selected French from a
  separate WebVTT file and from an MKV with embedded English and French.
- Off in mpv suppressed the English default in a fresh browser. Selecting
  English and then Off there disabled the embedded default in mpv. Stale
  profile writes returned 409. Removing a grant blocked both reads and writes.
- Generated API, type checks, 419 TypeScript and five desktop tests, builds,
  strict Clippy, 59 worker unit tests and seven integration tests with MinIO
  passed. Phase 7 series, audio and mpv, Phase 5 sidecars and cleanup passed.
  Next check embedded subtitles when mpv opens an alternate soundtrack.

## Cycle 159: play alternate soundtracks directly in mpv

On `c83b7f0` a saved French soundtrack sent a compatible MKV through HLS,
leaving its embedded captions behind. A player can now opt into choosing
audio by file stream index. Desktop mpv does this when opening a file.
Explicit changes in an existing conversion still use the worker.

- The same MKV played directly on both a reused and a fresh headless
  libmpv instance. File stream 3 mapped to audio ID 2 with French subtitles
  selected. A separate paused open held at 500 ms until Play.
- A missing stream initially left the browser paused. Ignoring mpv’s
  temporary pause during selection preserved play intent. One browser retry
  played the French tone at 879 Hz with a French cue at 7.33 seconds.
- The worker chose direct delivery for an alternate on encrypted MinIO
  and a local TrueHD track. A 160 kbps limit or a stereo limit on
  a six-channel track still produced converted audio at the right frequency.
- Workspace and desktop Clippy, 44 transcode tests, nine worker integration
  tests, 419 TypeScript and five desktop tests, API checks, type checks,
  builds, Phase 7 series, mpv, audio and cleanup passed. Next check actual
  rendered pixels for embedded image subtitles on macOS.

## Cycle 160: check embedded image subtitles on screen

Phase 7’s macOS window test now muxes a small generated PGS bitmap into
an H.264 MKV. FFmpeg preserves the original timestamps so the cue runs
from 2 to 3.5 seconds. ffprobe confirmed both packets. Rebasing the first
packet to zero in the initial fixture had cleared the cue before the seek.

- At 2.5 seconds the paused picture was blue. Selecting the PGS track
  turned the center pixel green. It stayed green during play and returned
  to blue at 3.542 seconds. A paused rewind to 2.5 seconds brought it back.
  Turning subtitles off and resizing to 390 × 700 restored the blue frame.
- The existing player passed without a playback change. ASS over H.264,
  HEVC, AV1 and offset fMP4, replay, surface removal, both headless tests,
  desktop Clippy and cleanup passed. This covers direct MKV on macOS.
  Embedded subtitles during conversion remain open. Next measure worker
  memory during remote conversion seeks.

## Cycle 161: remote conversion under load

`run_phase7_remote_load_e2e.py` imports an encrypted copy of the same
120-second, 56.3 MiB film already on raw MinIO. Four pairs of overlapping
remuxes alternate starts at 0 and 98 seconds. Both libraries rescan during
each pair. FFmpeg reads at 1.5× to keep the jobs live and predictable.

- Across three runs all 24 first frames matched the source byte for byte.
  Open through first decoded frame took 1.173–1.434 s raw and 1.313–2.032 s
  encrypted, including HTTP and FFmpeg decode. Both links played 440 Hz
  after each scan. Neither scan rediscovered a file.
- Worker-only RSS sampled about every 100 ms peaked at 261.0, 210.0 and
  283.6 MiB from 225.4, 171.6 and 225.8 MiB. Combined scratch peaked at
  2.8, 3.7 and 2.8 MiB and emptied after each pair. The test checks that
  even combined output stays below one full input for this short workload.
  Sampling can miss brief peaks and excludes FFmpeg and database memory.
- In the two repeat runs all eight third requests returned HTTP 429 with
  retry guidance. Only the two expected jobs had scratch directories.
  The next pair reused both slots. Both Rust remote conversion tests
  passed with MinIO, including bounded reads, cancellation and Cast.
- The separate 21,200-item probe measured p95 of 73.9, 104.2 and 32.4 ms for
  Watch, Listen and Read Home and 16.7 ms for `starlight` search. Phase 7
  audio, renewal and cleanup passed. Next check a storage connection that
  opens but stops sending data.

## Cycle 162: recover when encrypted storage goes silent

On `1feb4fa` Watch was still waiting after 18 seconds with a valid MinIO
response held back from Chromium. The shared browser reader now aborts
a storage read after 10 seconds without headers or further bytes. Progress
resets the timer. Closing the player cancels the read without requesting
a replacement. An idle timeout during opening uses the existing worker
fallback with fresh authorization for the same file.

- The read-only member resumed the movie at 5.25 seconds. Watch and Listen
  each made one replacement request, sought to 13.4 seconds and matched
  the original 64 bytes at offset 12,345. The large movie also recovered
  from a held first range with HTTP 206. Normal direct playback used zero
  worker media bytes. Revocation, denial, corruption and closing used zero
  too. The worker refused the replacement after revocation.
- Unit tests cover silent headers, a partial response, cancellation and a
  successful 16-second transfer. This verifies recovery during opening.
  It does not establish automatic recovery from later service worker errors.
- Type checks, 423 TypeScript and five desktop tests, builds, generated API
  check, Phase 2 web, Phase 5 Cast receiver tab, encrypted storage fallback,
  ranges and cleanup passed. Next check a raw S3 media element on a normal
  two-hour link.

## Cycle 163: renew a stalled direct media link

On `cb16b79` the browser was still waiting after 15 seconds with the first
raw S3 GET unanswered. No media error triggered renewal. The web player now
requests a fresh link after 10 seconds without progress while it needs data.
The renewal keeps the requested starting point and autoplay intent before
metadata arrives. The existing one-recovery limit applies to silent loads too.

- With normal two-hour links, Chromium and WebKit recovered at 5.250 seconds
  after 10.25 seconds and one renewal each. Holding both the original song
  and its replacement produced a stopped player with a retry. Play started
  a new direct session at 0.220 and 0.210 seconds respectively.
- Tests cover slow progress, a later stalled seek, cancellation, wireless
  playback, pause and a full buffer. The Phase 7 renewal suite also passed
  early refusals and mpv recovery. Phase 6 renewal recovered a 503 after
  1.02 seconds, paused at 26.25 seconds and 1.25×. Next during renewal
  started at 0.27 seconds and 1×. Phase 5 simulated AirPlay, type checks,
  425 TypeScript tests, five desktop tests and cleanup passed. Next check
  search state when a different profile takes over.

## Cycle 164: keep searches private across profile switches

On `52ef3ab` a kids profile inherited the last search text and the closed
dialog repeated the request in the background. The dialog now belongs to
one profile. Closing it cancels the request, drops unused results and
retains the text and scope only for that same profile.

- Chromium reopened the same search on the main profile. Escape cancelled
  a second search with a real result held back. Releasing it after switching
  profiles left the kids search blank with All selected and no background
  request. Searching explicitly returned no unrated songs.
- Phase 7 web and Phase 5 search and trickplay passed, including keyboard
  navigation, cross-section grouping and filters. The dialog fit at 390,
  820, 1280 and 1920 pixels in both themes with reduced motion. The review
  exposed a song showing 35% despite starting at zero. Check that next.
- Type checks, 425 TypeScript and five desktop tests, builds, generated API
  check and cleanup passed.

## Cycle 165: start songs from search at the beginning

Search showed 35% for a song with 14 seconds saved even though Play
started it from the beginning. Search, audio covers and the queue now use
the same rule for tracks and albums. Books and episodes keep their progress.

- With the saved position confirmed in the response, Chromium showed the
  artist and album without a percentage at all four widths in both themes.
  Play requested the start and the first sample was at 0.49 seconds.
- Next played the second tone at 0.12 seconds. After relaunch, a song left
  playing at 12.1 seconds returned paused at 6.9 seconds with the usual
  rewind. A second browser restored the same spot.
- Phase 7 web, Phase 6 launch restore, the web type check, 158 web tests,
  the web and embedded worker builds and the cleanup audit passed.

## Cycle 166: roll back a failed backup restore

On `533c06a` a rejected COPY row produced CLI exit 0 because its constraint
name contained `transaction_timeout`. The old error filter also accepted an
unsuccessful process without a matching diagnostic. A failed managed restore
left a cluster in the destination that blocked the next attempt.

- The CLI requires a successful single transaction. When a PostgreSQL 17
  client sends its unsupported timeout setting to PostgreSQL 16, the retry
  omits only that line in the SQL header. The same text in a data row
  survived unchanged. A failed COPY returned 1 without printing the private
  row, publishing a key or leaving tables. Correcting the source and
  restoring into the same destinations passed.
- The live worker's sealed backup restored into fresh managed PostgreSQL 17
  and Docker PostgreSQL 16. Both workers checked logins, identity, artwork,
  key permissions and all 25,484 decrypted MinIO bytes. Key escrow,
  wrong-passphrase and tampering checks passed.
- Phase 7 now runs both restore tests with disposable databases. CLI Clippy
  passed with the local SQLx strip override. Fixture isolation passed on
  success, failure and interrupt, including 272 UI loads during a web build.
  Cleanup audits passed. Next check room reconnect across a profile switch.

## Cycle 167: retire the old profile in sibling tabs

On `d482ebb` a profile switch in another tab left the old movie on screen
and triggered a new room connection even after the worker refused access.
Tabs sharing one login now discard the old profile's requests, player,
queries and views and load the new restrictions from the worker.

- Chromium held the second socket's real welcome, switched to Kids in
  another tab and released it. Both sockets closed with no third attempt,
  no movie, room, admin controls or media metadata left and no change to
  the separate login. Refresh kept the tab association. Signing in again
  as the same user ignored a delayed notification from the old login.
- Phase 7 players and web and Phase 3 web passed. Three clients waited
  3.2 s for the slow member. Maximum measured spread was 52 ms locally,
  57 ms after reconnect and 26 ms on encrypted MinIO with zero worker
  media requests. All 24 originals retained inode, size and modification time.
- All 11 worker room tests, 426 TypeScript and five desktop tests,
  type checks, builds, generated API check and cleanup audit passed.

## Cycle 168: private annotations and profile deletion

Kids received two of the main reader's annotations on a shared book.
The worker now uses the active profile for reads, edits, deletes, change
events, incremental sync and both exports. Edits and deletes also require
current access to the title.

- A populated upgrade through migration `0025` kept both profiles' notes on
  managed PostgreSQL 17 and Docker PostgreSQL 16. Deleting a profile removed
  only its notes. Earlier deletions left no owner to recover.
- The live worker refused cross-profile edits and deletes in both directions.
  Revoking a library blocked writes and restoring access revealed the original
  note. Database integration, events, profile and collection tests passed.
- Chromium synced a note between two sessions, then verified separate notes
  and Markdown downloads after a switch and reload. At 390 px, Escape backed
  out without a request. At 1280 px, a failed delete allowed a retry and
  the main note survived. Web type checks, build, 159 tests, database and
  worker Clippy and cleanup audits passed.

## Cycle 169: series progress under rating limits

The worker returned a restricted audiobook and all three volumes of an
ebook series to a profile allowed only the second volume. Chromium showed
an unrated title and its series after switching to a rated-only profile.

- The worker now applies the same rating rules as the library before it
  aggregates series and finds the next unfinished book. The live test got
  one eligible volume, number two, with the child's own progress. Changing
  the audiobook rating to PG restored its series. Main retained all volumes.
- Chromium showed an empty series list after the switch. The Phase 7 reader,
  worker reading tests, database integration and upgrade on both PostgreSQL
  versions, Clippy and cleanup audit passed.

## Cycle 170: private bookshelves and offline rules

A child could list the main reader's shelves and add one to the tablet's
offline rules. Shelves now belong to a profile. Counts follow current library
grants and rating limits. Both the requesting session and device must match
the shelf owner to see its name or use its membership for a plan.

- Migration `0026` kept existing shelf IDs, order, descriptions and membership
  on main. Populated upgrades on managed PostgreSQL 17 and Docker PostgreSQL 16
  preserved the main shelf after deleting a second profile with the same
  shelf name. The old schema had no profile association.
- Worker tests covered list, create, rename, delete, membership, conflicts,
  revoked and restored grants, changed ratings and offline plans. Two
  Chromium sessions used separate Favorites shelves. Only the device owner
  could select the shelf and see its name in Settings.
- Phase 7 Read and Phase 4 offline passed, including a denied download after
  revocation and encrypted MinIO sync after access returned. Web type checks,
  build, 159 tests, database and worker Clippy and cleanup audits passed.
- Full Phase 3 web passed. EPUB notes synced both ways, the PDF selection
  synced, an audiobook bookmark landed at 2.379 s, and Next opened volume
  two. All 24 originals retained their inode, size and modification time.

## Cycle 171: private skipped downloads

A playlist on a rated-only device planned zero bytes but exposed both
unrated songs in the skipped list. The worker now leaves each restricted
ID and title null and skips file lookup for blocked items. Settings groups
them by count even when an older worker sends the names.

- Chromium verified the actual response, zero planned files and one
  grouped explanation for two skipped tracks. The row fit at 390, 820,
  1280 and 1920 px in both themes.
- Worker tests covered two blocked episodes, the parent view, duplicate
  rules and visible items skipped for budget or missing files. Phase 4
  offline passed with encrypted MinIO. API generation and parity, type
  checks, 426 TypeScript tests, five desktop tests, protocol tests, worker
  and protocol Clippy and cleanup passed. The desktop rerun used default
  build settings after a stripped SQLx macro failed to load on macOS.

## Cycle 172: sync under the device's profile

Switching profiles with a sync plan in flight removed a child's saved
copy when the reply arrived. A delayed phone status reply also enabled
background sync after the switch. Settings now previews the device
separately and discards stale replies. Only the registered profile can
request a sync plan, download or report.

- Chromium held each reply until the switch. The desktop bridge double
  saw no removal or report and the phone double saw no configuration
  change. Switching back allowed a real empty plan to remove the stale
  entry and report once. This does not cancel a native write already
  in progress.
- Four worker tests passed, including a parent preview, denied report
  and preserved holdings. Phase 7 Read, Phase 4 offline, type checks,
  API parity, worker Clippy, 131 player tests, 159 web tests and 64 API
  client tests passed.
- Phase 5 offline sync passed with the Swift engine on macOS and the
  Android JVM tests. Both repaired missing and shortened MinIO downloads
  byte for byte. Swift resumed 131,072 bytes. Car playback after link
  expiry reached 22.334 s on macOS and the Android range test sought to
  22 s, with zero worker media bytes. Cleanup passed. Physical devices
  and OS-scheduled background runs still need testing.

## Cycle 173: preserve desktop downloads on invalid responses

An empty plan addressed to a different device removed a saved copy. The
desktop client now verifies the device ID, file rows, total bytes and
budget before reconciling. A failed check leaves the previous report
and downloads intact.

- Chromium changed the device ID in one reply and gave an empty file
  list a nonzero byte total in another. Neither reply caused a removal or report through
  the desktop bridge double. Retry with a genuine empty plan worked.
- Twelve invalid cases and a multipart item exactly at budget passed.
  The 144 player tests, 159 web tests, type checks, embedded build,
  Phase 7 offline, Phase 4 encrypted MinIO sync and cleanup passed.

## Cycle 174: repair desktop downloads

Sync trusted the manifest after a file disappeared. Desktop playback
served 32 zero bytes from a 1 KiB partial copy. Sync now uses the actual
sizes on disk and reports only complete copies. Removing one reference
keeps the file if another entry still uses it. Playback checks the open
file's length before serving a range.

- The Rust desktop test used a 210 KiB original on Docker MinIO. It
  recovered the first 32 bytes from S3, repaired the file byte for byte,
  rejected a changed expected size and read across a chunk boundary with
  a dead source URL. The size check cannot detect same-length corruption.
- Phase 4 Chromium used a desktop bridge double to simulate a missing
  file and one short by a byte. Both downloaded again. Two syncs with a
  complete copy caused no downloads. Pausing removed it once.
- Desktop Clippy, formatting of changed Rust files, five desktop tests,
  148 player tests, 159 web tests, type checks, the embedded build,
  Phase 7 offline and cleanup passed. The default loader reported no
  libmpv. With the library supplied explicitly, real headless mpv decoded
  HEVC, AV1 and MKV, sought paused and replayed with sidecar selections.

## Cycle 175: stream desktop downloads into private files

The desktop app used to hold the entire encrypted response and its
plaintext in memory. A test origin paused after one chunk and the app
wrote nothing. The downloader now authenticates the header and each
chunk, writes one chunk at a time and publishes the file only after
the expected sizes and end of stream agree. HTTP errors omit signed URLs.

- The first 64 KiB reached disk with no group or other access while the
  origin still held the rest. Cancelling the future, damaging the last
  chunk, truncating it and appending a byte all preserved the old file
  and removed the partial download. A valid retry replaced it.
- An 8 MiB exact multiple of the chunk size and an empty file round
  tripped. An invalid empty file failed authentication. A 404 omitted
  the signed query. Seven desktop tests passed with Docker MinIO and
  real headless libmpv. Rust formatting, desktop Clippy and cleanup passed.
  This tests cancellation in process. Forced exit remains unverified.

## Cycle 176: open the next volume from Progress

Next was disabled for every audiobook and any ebook outside the Read
home response. It now loads the selected volume with current access
and progress. Only the latest selection on the open page can start
reading or listening.

- With 101 indexed EPUBs and one audiobook, both affected buttons were
  disabled before the change. A simulated 503 exposed a second issue
  with lost keyboard focus. A second Enter now opens the older volume.
- At 390 px a tap requested the exact 5,250 ms saved from another client.
  Playback advanced to 5.311 s. Delayed replies started no sessions after
  leaving Progress or switching profiles. Reviewed the audio row at 390,
  820, 1280 and 1920 px in light and dark themes with reduced motion.
- Type checks, 159 web tests, 148 player tests, the embedded worker,
  Phase 7 Read and book series, Phase 3 web and cleanup passed.

## Cycle 177: safe annotation retries

Two simultaneous deliveries created two highlights and a stale edit
overwrote a newer note. A client can now supply a stable ID and expected
profile for a new annotation, then use the returned revision to protect
edits and deletes. Existing clients can still omit those fields.

- A live worker on PostgreSQL returned one ID and timestamp for both
  requests. Replay preserved a later color change and returned a tombstone
  after deletion. Another profile, account or book could not take the ID.
  Late saves for the wrong profile and stale edits and deletes returned
  409. A matching revision allowed the change.
- Generated the API separately after the first audit flagged generated
  files. Parity, five protocol tests, managed and external database tests,
  populated upgrades, worker tests, Clippy, type checks, 371 TypeScript
  tests, Phase 7 Read and cleanup passed. Offline client queuing remains.

## Cycle 178: keep notes through disconnection

Without a connection, Add note never opened the editor. The shared reader
now keeps unsent changes by server, user, profile and annotation. It
retries after profile confirmation and reconnect. The open title exports
local changes. The library export uses the worker's synced copy.

- Chromium opened a real EPUB and exported a note with the browser offline.
  A second profile saw nothing after reload. Losing the POST reply and
  reopening produced one note. Lost PATCH and DELETE replies reconciled
  against the worker after HTTP 409 and 404.
- An edit during replay originally reused an old revision. Reconnecting
  while typing also caused a false conflict. Both now use the acknowledged
  revision. Genuine conflicts preserve the worker edit and a downloadable
  draft until confirmed discard. Revoking a member's library blocked replay
  and hid the draft and export after refusal. Restoring access recovered it.
- Reviewed confirmation at 390, 820, 1280 and 1920 px in both themes.
  Type checks, 377 web, player and API client tests, the embedded build,
  Phase 7 offline notes, Read and book series, Phase 6 offline progress,
  Phase 3 web and cleanup passed. Pending text stays in browser local
  storage without separate encryption. Offline cold starts and physical
  device sync still need testing.

## Cycle 179: compare playback paths during scans

Three runs of `run_phase7_playback_perf_e2e.py` each played the same synthetic 36-second,
960×540 WebM with 5.1 audio on the same Mac and embedded worker build.
Each Chromium context advertised VP9 and Opus. The only changes were
an MP4-only container list, a two-channel limit or a 1.5 Mbps cap.
The worker chose the path. A separate default-client channel test
recovered from AAC rejection in two opens and decoded 880 Hz on both
sides. The table excludes that retry.

| Path | Play to first frame (ms) | Seek (ms) | Sampled CPU (s) | Peak RSS (MiB) | Scratch (MiB) | Worker media (MiB) | Output speed |
|---|---:|---:|---:|---:|---:|---:|---:|
| Direct | 496–512 | 18–19 | 0.35–0.37 | 91.8–92.1 | 0 | 10.30 | — |
| Remux | 412–512 | 16–19 | 0.19–0.25 | 85.4–92.4 | 7.82 | 7.82 | 209–336× |
| Stereo conversion | 431–530 | 19–21 | 0.29–0.60 | 113.1–114.1 | 8.35 | 8.35 | 85–153× |
| Adaptive software encode | 562–579 | 18–19 | 7.93–9.72 | 457.0–459.1 | 7.61 | 5.36 | 16–20× |

- The browser rendered the opening marker, played through three scans,
  sought to the red frame at 26.500 s and played to the end. All 12 runs
  measured 879 Hz before and after seeking, with one session, zero stalls,
  zero dropped frames and empty scratch after stop. These seeks were to
  generated content. Cycle 68 covers seeking beyond it.
- Media totals use the worker's stream and transcode counters, including
  repeated ranges. The input was 8.12 MiB. Output speed divides the clip
  length by time from request to observing all final playlists. Samples
  every 75 ms plus collection time include the worker, supervisor and
  FFmpeg. Brief peaks and process exits can be missed, especially for
  remux. CPU is a lower bound. Browser and database costs are separate.
- For comparisons on this host, investigate repeated medians above 1 s
  to first frame, 100 ms for a buffered seek or 575 MiB peak for full
  conversion, or below 10× for this encode. Repeat on slower hosts to
  establish their own baselines. Keep checking decoded output and cleanup
  on every host.

Three independent `perf_probe_test` runs each seeded 21,200 items and
timed 13 endpoints with 25 samples after three warmups. All passed,
including fixture cleanup. Watch, Listen, Read and search p95 exceeded
Cycle 161's 73.9, 104.2, 32.4 and 16.7 ms. Listen's median stayed
between 143.6 and 148.6 ms despite the variation in its tail.

| Run | Watch home p95 (ms) | Listen home p95 (ms) | Read home p95 (ms) | starlight search p95 (ms) |
|---|---:|---:|---:|---:|
| 1 | 100.0 | 381.8 | 60.0 | 53.7 |
| 2 | 181.7 | 161.5 | 49.3 | 26.6 |
| 3 | 186.2 | 178.2 | 53.6 | 27.7 |

## Cycle 180: faster catalog shelves and complete episode cards

Continue Watching returned no season or episode number for a played
episode. Watch and library listings also fetched progress once per card.
They now use the shared batched lookup for progress and details. Queries
restricted to non-track kinds skip the song-copy joins. All still apply
library grants and profile ratings. Tracks and mixed lists retain the
preferred-copy rules. Listen still reads its shelves in one snapshot.

The host was faster even on unchanged endpoints than during Cycle 179.
To isolate the change, we alternated the previous and updated debug
binaries on the same Mac. Each had three fresh 21,200-item databases,
three warmups and 25 timings per endpoint per run. These are medians
of each build's three reported percentiles, in milliseconds.

| Request | Previous p50 | Updated p50 | Previous p95 | Updated p95 |
|---|---:|---:|---:|---:|
| Watch home | 64.2 | 31.4 | 70.9 | 35.7 |
| Movies | 30.4 | 10.9 | 31.5 | 11.9 |
| Unwatched movies by date added | 28.0 | 9.1 | 28.7 | 9.4 |
| Listen home | 92.0 | 68.6 | 95.9 | 73.9 |
| Albums | 26.2 | 18.9 | 27.2 | 20.1 |
| Tracks | 42.1 | 42.0 | 43.3 | 47.7 |
| Read home | 25.9 | 19.1 | 32.4 | 20.0 |
| starlight search | 15.5 | 15.0 | 16.5 | 16.4 |

The track query is unchanged. Its median stayed steady and p95 rose
4.4 ms. One earlier Watch run reached 242.4 ms p95. These comparisons
do not establish a cause for every latency spike.

- The regression now returns season 2, episode 7 and 30 s of progress.
  A movie on two shelves showed 12 s in both places. Switching to a PG
  child profile hid the restricted titles and cleared the movie progress.
- A queued rescan cleared the duplicate-song test's artificial missing
  flag between Listen and search. The test now requires rediscovery on
  reattachment before separately simulating loss. Three focused runs
  and all 13 integration tests passed, including simultaneous scans,
  permissions, playlists and MinIO. Strict DB and worker library Clippy,
  the embedded build, Phase 7 Listen, Read, web and cleanup passed.

## Cycle 181: find FFmpeg and ffprobe in worker installations

A relocated worker ignored its packaged tools in favor of the shell's
copies. All eight launch sites now use the same discovery rules, including
HLS after the supervisor changes to a private scratch directory. An
explicit `PRISM_MEDIA_TOOLS_DIR` pins both programs. The encoder list
formerly reported software even when FFmpeg could not start.

- `run_phase7_media_tools_e2e.py` ran the real worker and managed
  PostgreSQL with a sibling tool directory, a macOS app resource layout
  without media tools on PATH, an explicit directory with spaces and
  ordinary PATH lookup. Each produced two soundtracks, seek previews
  and a remux whose alternate track decoded at 440 Hz.
- Removing the configured probe produced a redacted warning. After
  replacement, Rescan everything recovered the stream details. Losing
  FFmpeg returned a redacted 500 for the encoder list and playback,
  without using a second installation. Restoring it let the remux play
  even with encoder listing disabled. No restart, changed input or
  leftover scratch. The bundle case moved a worker into an app layout.
  Signed desktop distribution and other operating systems remain open.

The full identification benchmark used local providers before and after
the change. Counts matched in every kind and mode. All columns below
are correct / total. Every kind had zero wrong, unexpected Pending or
missing files in both modes. The only incompletes were the same four
unconfirmed movie years in keyless mode. A collection grouping job was
queued at scoring in each run.

| Kind | With TMDB | Keyless |
|---|---:|---:|
| Audiobook | 23/23 | 23/23 |
| Comic | 7/7 | 7/7 |
| Ebook | 25/25 | 25/25 |
| Episode | 78/78 | 78/78 |
| Extra | 14/14 | 14/14 |
| Ignore | 24/24 | 24/24 |
| Movie | 84/84 | 80/84 |
| Expected Pending | 36/36 | 36/36 |
| Podcast | 16/16 | 16/16 |
| Subtitle | 3/3 | 3/3 |
| Track | 54/54 | 54/54 |
| Total | 364/364 | 360/364 |

The embedded worker build, 167 core, media and transcoder tests,
strict Clippy and 22 MinIO integration tests passed. Automatic
VideoToolbox opened in 388 ms locally and 383 ms on MinIO. FFmpeg
decoded the selected 440 Hz at 6.25 s with aligned 960 and 480 wide
renditions. NVENC, QSV, VAAPI and AMF fell back once to software.
The 2 Mbps cap still selected software. The recovery suite verified
interruption, redacted errors, idle expiry and cleanup on external
PostgreSQL.

## Cycle 182: keep settings intact on port conflicts

A second worker on an occupied port created a new data directory.
On an existing worker it saved a provider key even though startup
failed. The worker now binds the actual serving socket first and
keeps it until shutdown. It starts accepting requests after setup.

- `worker_port.py` reproduced both writes with the previous binary.
  The updated binary reported the bind error and left the original
  listener accepting connections, with no new files or provider change.
  On the released port the same worker ID and session worked. A
  successful launch with the test key persisted it without returning it.
- The new recovery test passed with managed PostgreSQL and a separate
  Docker PostgreSQL 16 database. Worker integration, environment settings,
  strict worker library Clippy and cleanup passed.
- Xcode 27.3 now offers the Apple TV 4K third-generation 1080p simulator
  on tvOS 27.0. The standalone Apple TV suite passed through TVOS.4.
  The UI test signed in by code and found the scanned movie on Home in
  13.5 s. The shared Swift suite skipped four fixture-only tests. The
  integrated run and physical TV playback remain separate checks.

## Cycle 183: integrated acceptance through Phase 6

The car test registered a Kids phone and sent its report from the parent
session. The worker correctly returned 404 under Cycle 172's profile rules.
The test now reports as Kids, checks that only the allowed song survives
and verifies that a late parent report gets 404 and leaves the song in place.

- Both car tests, all four offline tests and strict Clippy passed. The full
  Phase 7 command then passed Phases 1–6 together. Each phase left its
  checkout unchanged and removed its services and data. Both workspace
  runs passed 428 tests. The two benchmarks ran separately as scheduled.
  Phase 1 used the four-second synthetic movie fallback.
- The Apple TV simulator signed in by code and loaded Home in 7.64 s.
  Three browsers stayed within 45 ms on local playback, 60 ms after
  reconnect and 39 ms on encrypted MinIO. Watch and Listen direct reads
  used zero worker media bytes. The shared Swift suite skipped four
  fixture-dependent tests outside their live harness.
- Identification scored 364/364 with the TMDB double and 360/364 keyless.
  Only four keyless movie years were incomplete. Every kind had zero
  wrong, unexpected Pending or missing results in both modes.
- Phase 7 passed fixture isolation, recovery, restore, relay, desktop
  pixels and the browser suites through mpv. The 21,200-item catalog's
  Watch, Listen and Read home medians were 29.9, 68.4 and 18.5 ms.
  Automatic VideoToolbox starts took 386 ms locally and 387 ms on MinIO.
  The macOS AVPlayer and Android JVM car tests passed locally and on S3.
  Physical playback remains unverified.
- The run then stopped in `run_phase7_native_failure_e2e.py`. WebKit
  loaded the replacement at file time 7.330 s. All nine new fragments
  decoded, but the player clock stayed near zero for eight seconds after
  Play. Cleanup passed. The rest of Phase 7 still needs a full run.

## Cycle 184: resume native HLS on the requested frame

The browser used to seek on every first `canplay`, even when a finished
playlist had already decoded the requested frame. Skipping that seek on
a growing playlist also proved unsafe. WebKit showed zero while paused
and jumped to six or eight seconds on Play. The old check mistook this
jump for successful playback. The player now anchors a growing playlist
and only corrects a finished one if the position differs in milliseconds.

- Two unit checks and WebKit caught the redundant seek. The stronger
  browser test caught the eight-second jump at the Play event. It checks
  the paused position after decoding all fragments and the resume time,
  then requires playback past the burst at 1.25×.
- Three consecutive WebKit recovery runs passed with a rebuilt worker.
  One growing playlist sought once. Two finished playlists needed no seek.
  All three kept the 7.330 s file position, French captions and 880 Hz
  track and played through the burst. Listen recovered its 440 Hz track,
  timed out a held diagnostic and cancelled the next one on Stop.
- Native HLS timing passed, including a delayed six-segment start and
  ten conversions on one slot. Player and web typechecks, 317 unit tests,
  builds and cleanup passed. The original clock freeze and one earlier
  Listen diagnostic timeout were intermittent. The full run is still due.

## Cycle 185: retry an interrupted first boot

PostgreSQL 17 wrote `PG_VERSION` before `global/pg_control`. After an
interruption the old worker tried to start that partial database and
exited again. Prism now runs `initdb` in a private sibling directory for
a new managed cluster and publishes it by rename only after success.
Pre-existing directories still initialize in place to preserve mount
points. Existing partial clusters require owner inspection.

- The new recovery case interrupted real `initdb` after the version file
  appeared with PostgreSQL's own cleanup disabled. Three runs and the
  recovery suite removed the partial cluster, bootstrapped on retry and
  kept the worker ID and owner session after restart.
- A separate forced worker exit after `initdb` finished left an unpublished
  directory with mode 0700. Retry created a different cluster. Prism
  ignores abandoned directories. The fixture removed both at cleanup.
- Fourteen database tests passed with managed PostgreSQL 17 and external
  Docker PostgreSQL 16, including populated migrations. An owner file
  survived refused initialization. An existing empty folder kept its
  inode. Four desktop smoke tests with MinIO, strict database Clippy,
  the worker recovery suite and cleanup passed.
- After Cycle 184 the remaining 15 Phase 7 browser suites passed with a
  clean audit. Four playback paths showed a first frame in 412–563 ms,
  with zero stalls or dropped frames. Encrypted Listen renewed at 280.5 s
  with zero worker and relay media bytes. The full chain is still due.

## Cycle 186: keep concurrent movie versions together

One scan lost the catalog links for a movie and its subtitle. A normal
repeat passed. Holding one file mid-merge reproduced both missing links
reliably. Another rescan returned HTTP 500 when it found new subtitles
while the destination was changing. Neither failure removed source bytes.

- Automatic matches now serialize by library, provider and movie ID.
  The worker publishes metadata, moves files, labels versions and
  carries over collections, extras and missing artwork in one database
  transaction. A subtitle scan follows the playable file across the move.
- The two overlap tests kept all three cuts playable, the original poster,
  a backdrop, a bonus clip, the locked cut and its title, and both existing
  and newly discovered subtitles. The repeated scan kept the same counts.
- Each cell below gives **correct / incomplete / unexpected Pending /
  wrong / missing** for the full local-provider benchmark. The two keyless
  runs agreed. A second run before the fix scored 364 correct with TMDB.

| Kind | TMDB before, affected run | TMDB after | Keyless before and after |
|---|---|---|---|
| Audiobook | 23/0/0/0/0 | 23/0/0/0/0 | 23/0/0/0/0 |
| Comic | 7/0/0/0/0 | 7/0/0/0/0 | 7/0/0/0/0 |
| Ebook | 25/0/0/0/0 | 25/0/0/0/0 | 25/0/0/0/0 |
| Episode | 78/0/0/0/0 | 78/0/0/0/0 | 78/0/0/0/0 |
| Extra | 14/0/0/0/0 | 14/0/0/0/0 | 14/0/0/0/0 |
| Ignore | 24/0/0/0/0 | 24/0/0/0/0 | 24/0/0/0/0 |
| Movie | 83/0/0/0/1 | 84/0/0/0/0 | 80/4/0/0/0 |
| Expected Pending | 36/0/0/0/0 | 36/0/0/0/0 | 36/0/0/0/0 |
| Podcast | 16/0/0/0/0 | 16/0/0/0/0 | 16/0/0/0/0 |
| Subtitle | 2/0/0/0/1 | 3/0/0/0/0 | 3/0/0/0/0 |
| Track | 54/0/0/0/0 | 54/0/0/0/0 | 54/0/0/0/0 |
| All | 362/0/0/0/2 | 364/0/0/0/0 | 360/4/0/0/0 |

The four keyless films still lack reliable release years. The benchmark
checks missing files separately from wrong answers, with unchanged
baselines. Replaying the original results failed for both affected kinds.
All 24 related integration tests passed with disposable PostgreSQL and
MinIO, including playback, profile restrictions and source changes.
Strict worker and database Clippy and cleanup passed. The combined run
before this change stopped waiting for account deletion and upload
reservation to overlap. The next step is to reproduce that timeout.

## Cycle 187: isolate concurrent request tests

The account removal test timed out once during integrated acceptance
and passed eight times alone. Its helper counted every blocked writer
in the database. Holding a scan update on an unrelated source made the
upload lose its place in the queue and return 409 instead of 201. The
original timeout did not record enough detail to establish its cause.

The helper now follows PostgreSQL lock dependencies back to the test's
own transaction. It observes the first writer before starting the second
and reports how many waited on timeout. The ten-second deadline and
both request orderings remain. No upload or account policy changed.

With the unrelated update still waiting, the account test passed six
focused runs and the full group. All 66 tests across Phase 7.3a and
the user suite passed with disposable MinIO and PostgreSQL, including
the two movie merge races. Strict worker test Clippy and cleanup passed.
Rerun the unskipped chain on both changes.

## Cycle 188: silent tray launch and close during playback

The macOS desktop shell now disables Tauri's default foreground activation
when launched in the tray. Explicit window opens keep their usual behavior.
As specified in Phase 3, closing hides the WebView and keeps the host alive.

- Phase 7.4 now starts the production shell with a blank private WebView,
  a disposable home and managed PostgreSQL. AppKit reported a background
  accessory with no focused window. The fixture put a transparent window
  behind the other apps and issued a real close request twice.
- Closing preserved all 3,778,541 requested bytes of a live HTTP range.
  The same HLS session decoded 440 Hz before and after close. Restart
  replaced the PostgreSQL process, retained worker identity and sign-in,
  returned 404 for the old conversion and decoded a new one.
- The Tauri plugin wrote a RunAtLoad plist with the executable and
  `--tray` in the temporary home. Relaunch kept the catalog and removed
  the plist when disabled. Both quits removed owned HLS output and stopped
  PostgreSQL. The original media was byte-identical. An actual OS login
  and the packaged application remain unverified.
- All seven desktop tests, real libmpv and AppKit pixel checks, desktop
  Clippy, fixture isolation and cleanup passed.

### Integrated result before the tray extension

`bash tests/e2e/run_phase7_acceptance.sh` passed on `1f7849f` in 102
minutes without phase skips or filters. Both Rust workspace passes ran
431 tests. All 34 Phase 7 suite invocations and 12 cleanup audits passed.
The benchmark repeated Cycle 186's corrected scores. The account race
passed in both workspace runs and Phase 7.3a.

- The tvOS simulator signed in and loaded Home in 7.1 seconds. WebKit
  resumed the damaged Watch session at 7.330 s with French subtitles,
  880 Hz and 1.25× playback. Ten native conversions released the sole slot.
- Real VideoToolbox opened in 460 ms locally and 650 ms on MinIO. Four
  playback paths produced first frames in 413–578 ms and sought in
  15–34 ms, with no stalls or dropped frames. Under competing MinIO
  reads and seeks, worker RSS peaked at 225.7 MiB and scratch at 2.8 MiB.
- Browser room spread peaked at 77 ms on reconnect and 8 ms on encrypted
  playback. Encrypted Listen renewed at 280.5 s and read 5,440,816 bytes
  over 12 MinIO ranges, with zero worker and relay media bytes.

## Cycle 189: upgrade a populated worker

Phase 7.3 now boots the current worker over a catalog created with
migrations 0001–0012 on both managed PostgreSQL and a separate Docker
PostgreSQL database. The worker applies the remaining migrations. The
fixture uses the old schema with synthetic rows and real media. No
shipped migration changed.

- The original identity, owner and member sign-ins, read grant, private
  library denial, locked title, file ID, shelf membership, rating and
  preferences survived. A tablet refreshed its pre-upgrade session and
  kept the Kids profile. Its movie and stream requests returned 404.
  The two profiles saw only their own notes on the shared book.
- A stale progress update left the old 3 s position intact. All three
  sessions survived restart and the member read back the new 6 s position.
  A 4,096-byte range matched the original each time. The saved software
  encoder and three-second setting produced four independent segments.
  FFmpeg decoded picture and sound on both starts in both modes. The
  source file was byte-identical afterward.
- Six worker upgrade and settings tests, three migration tests, profile
  state and reading tests, focused strict Clippy and cleanup passed.

## Cycle 190: recover interrupted desktop downloads

Killing a desktop downloader left a 64 KiB plaintext fragment on disk
after relaunch. New downloads lock a private file before giving it a
Prism partial filename and keep the lock through publication. On startup,
the desktop decryptor removes abandoned partials that it can lock.

- A second decryptor left the active download alone. After a hard kill
  the test read the first verified chunk, then reopened the cache. Only
  the abandoned download disappeared. The earlier copy, an unrelated
  file, a directory and a symlink survived. A retry published the full
  262,147 bytes.
- All seven desktop tests passed with Docker MinIO and real headless
  libmpv, along with desktop Clippy, formatting and the cleanup audit.
  The forced exit test runs in Phase 1 of the full chain on macOS.
- Old unmarked temporary files cannot safely be attributed to a download.
  If the filesystem cannot lock or mark a file, Prism logs the failure
  and still cleans up on normal cancellation or error.

## Cycle 191: stop desktop downloads when a profile leaves

A late download or removal could overwrite the next login's manifest.
The desktop bridge now owns a Tauri resource for each transfer. Rust
stages the authenticated file until the initiating view confirms
publication. Discarding the handle stops a pending read or drops the
staged file. Downloads still run one at a time without holding the
loopback server lock across S3 reads. Sign-out retires the profile
before waiting for the worker. The shared vault checks ownership again
before recording a native result.

- Both late-result unit cases failed before the change. Chromium used
  the desktop adapter with a Tauri transport double, a live worker and
  encrypted MinIO. With logout held open, the adapter discarded the
  transfer. Releasing the successful result after another account signed
  in caused no publication, manifest entry or report.
- The Rust test removed a real Tauri resource after 64 KiB with the
  origin still paused. The read stopped within the two-second test
  deadline. Discard after the final chunk also kept the earlier copy.
  Only explicit publication replaced it. These checks cover each side
  separately. Packaged WebView transfer testing remains open.
- All 458 JavaScript tests, type checks, web build, API check, Phase 4
  offline, Phase 7 offline and web, desktop Clippy, seven desktop tests
  with MinIO and libmpv, tray lifecycle and cleanup passed. The desktop
  build used its defaults after macOS rejected a stripped SQLx macro.

## Cycle 192: mixed imports through a linked relay

A video podcast uploaded without its folder stayed in Pending even
though its MP4 genre was Podcast. The worker now uses explicit podcast
tags from the container, reads the show and episode title and keeps
missing numbers and dates from the file name.

- Chromium lost direct API access after sign-in. Import All sent a
  movie, TV episode, FLAC, M4B, audio and video podcasts, EPUB and PDF
  to each destination. The worker folder received 5,446,210 bytes via
  relay. Losing the first PATCH reply led to one HEAD at 5,242,880
  bytes and no duplicate write. Encrypted MinIO received 5,448,146
  bytes in nine direct parts without Prism credentials. Losing a
  completion reply replayed the same upload and returned the same object.
- With providers unreachable, the TV episode waited for review. A
  manual match filed it. Two scans per destination found zero new
  objects and preserved all eight file and item IDs. Each worker read
  matched the original SHA-256. Original inodes and timestamps survived.
- A second browser decoded picture and sound in Watch and audio in
  Listen. This Chromium build needed HLS for H.264. The encrypted path
  asked for conversion and reopened the same file after confirmation.
  The standard Phase 7 glob includes this test.
- All 101 media unit tests, focused strict Clippy, formatting and the
  cleanup audit passed. The full benchmark counts below were unchanged
  before and after. Each scoring snapshot had one collection grouping
  job queued. No baseline changed.

| Kind | TMDB correct | Keyless correct | Incomplete TMDB / keyless | Unexpected Pending | Wrong | Missing |
|---|---:|---:|---:|---:|---:|---:|
| Audiobook | 23 | 23 | 0 / 0 | 0 | 0 | 0 |
| Comic | 7 | 7 | 0 / 0 | 0 | 0 | 0 |
| Ebook | 25 | 25 | 0 / 0 | 0 | 0 | 0 |
| Episode | 78 | 78 | 0 / 0 | 0 | 0 | 0 |
| Extra | 14 | 14 | 0 / 0 | 0 | 0 | 0 |
| Ignore | 24 | 24 | 0 / 0 | 0 | 0 | 0 |
| Movie | 84 | 80 | 0 / 4 | 0 | 0 | 0 |
| Expected Pending | 36 | 36 | 0 / 0 | 0 | 0 | 0 |
| Podcast | 16 | 16 | 0 / 0 | 0 | 0 | 0 |
| Subtitle | 3 | 3 | 0 / 0 | 0 | 0 | 0 |
| Track | 54 | 54 | 0 / 0 | 0 | 0 | 0 |
| Total | 364 | 360 | 0 / 4 | 0 | 0 | 0 |

## Cycle 193: keep TMDB credentials out of errors

A member received the configured v3 API key in a movie search error
when a disposable provider returned HTTP 401. Search, metadata and
artwork calls now return the operation and status or a short transport
error. They omit request URLs, response bodies and credentials. The
TMDB client's debug representation also omits its configuration.

- The embedded worker returned redacted errors for 401, 429, 503,
  malformed JSON and a dropped connection. Members could search but
  could neither read nor change provider settings. No test credential
  appeared in the worker logs.
- An admin changed a v3 key to a read token during a held member
  search. The next search used the token immediately, and the old
  request completed normally. Blank replacements failed without
  removing the key. An unreadable settings record now returns its
  error instead of silently writing defaults.
- Four starts verified token persistence, cancelled and confirmed
  removal, no keyless movie request to the provider, and the environment
  overriding a newly saved token. Reviewed both dialogs in both themes
  at 390, 820, 1280 and 1920 px. Keyboard confirmation and first-run
  setup passed. The provider test runs in Phase 7.
- Both full identification modes matched every count in Cycle 192
  before and after. The four keyless movie years remain incomplete.
  All 102 media tests, five worker tests, strict focused Clippy,
  458 JavaScript tests, type checking, builds, API drift and cleanup
  passed.

## Cycle 194: recover an interrupted encrypted stream

A connection reset after the first frame returned no bytes to the
service worker. An open stream now retries the same encrypted range
once after a lost connection, idle timeout, incomplete response or
temporary server failure. It checks ownership again before retrying.
Opening a file still uses the existing authorized fallback.

- Chromium read 128 bytes matching the original after a reset, a short
  response, HTTP 503 and ten seconds without a response. Each took two
  storage requests. Repeated resets stopped after two attempts. A
  missing object and a corrupt chunk stopped after one. Corrupting the
  retry also returned zero bytes. Closing cancelled a pending read.
- Watch started in 1.775 seconds after 4,195,328 bytes from MinIO for a
  14,061,983-byte movie. A seek to 68.25 seconds after expiry took 56 ms
  and one renewal. Listen retried an interrupted seek to 280.5 seconds
  at the same offset and stayed paused. Each player used one session
  and zero worker media bytes.
- Phase 5 encrypted ranges, startup fallback and the browser Cast
  receiver passed along with type checks, 470 JavaScript tests, builds,
  API drift and cleanup. Physical receivers remain unverified.

## Cycle 195: refresh Pending when filing finishes

The first workspace run passed 435 tests. Phase 3 later saw a tagged
song in Pending from a request made before the song appeared in Listen.
The item and its source finish separately. A client refreshing on the
title event could retain an old row because the worker never announced
the final source update. The regression received no Ready event in 30 s.

- Audio, books, video podcasts, already filed objects and failed matches
  now use the same processing notification after saving the source state.
  The test reads Pending immediately on Ready. The tagged song was gone,
  the unnamed song remained available and only that song reached AcoustID.
- Live sockets delivered the shared song's completion to its owner and a
  permitted member. Private processing stayed off the member's socket and
  file processing stayed off the restricted profile's socket. The client
  test covered a second refresh after the first batch had already run.
- Before and after, both full benchmark tables matched Cycle 192 by kind.
  TMDB had 364 correct. Keyless had 360 correct and four missing movie
  years. Neither mode had unexpected Pending, wrong or missing results.
- Strict worker Clippy, 22 focused worker tests, web type checking, 166
  web tests, the rebuilt worker, Phase 3 browser tests, Phase 6 live sync
  and review, mixed relay imports to local and encrypted storage and the
  cleanup audit passed. Maximum browser spread was 99 ms on reconnect and
  49 ms on encrypted playback. The unskipped full chain is still due.

## Cycle 196: resume and skip on Apple TV using the original movie clock

AVPlayer sought 7.33 seconds into a conversion that already started
at 7.33. It decoded black where the original frame was red. A growing
playlist could also jump six seconds on Play or reject an early skip.
The TV client now uses the returned stream offset, anchors startup,
uses the full movie duration and reopens the same file when a growing
conversion cannot reach the end of a marker. Dismissal releases the
conversion or local decryption URL and saves the final file position.

- Muted macOS AVPlayer decoded the red patch (254, 0, 0) on all three
  paths. The converted VP9 movie, MKV remux and direct MP4 opened at
  player times of 0, 1.33 and 7.33 seconds respectively. The source
  offsets were 7.33, 6 and 0 seconds.
- All three skipped to 11 seconds paused. At normal encoding speed none
  reopened. With FFmpeg paced at 1.5×, only the full conversion reopened
  on the single available slot. All stopped playlists returned 404.
  A different browser session saw 11,000 ms and 45.79–45.83% in all
  cases, even after replaying an older heartbeat.
- The paced test runs in Phase 7. Swift tests, the tvOS build, simulator
  code sign-in and Home, and cleanup passed. Video decoding was on the
  Mac. Physical Apple TV playback and remote control remain unverified.

## Cycle 197: resume a growing playlist when the browser attaches late

Up Next could observe a response from the previous episode's final seek.
The test now checks the visible destination and the first playback request
after Play now. With paced FFmpeg, episode one reopened at 23,508 ms.
Episode two then started at zero with the saved French soundtrack.

A separate failure surfaced during mpv fallback. On a playlist refresh
before Chromium attached, hls.js applied the six-second origin twice.
The first buffered range began at 12.001 s and playback jumped to 16 s.
The French cue was present but a paused seek back to 7.330 s stalled.
Prism anchors the worker's EVENT segments until timestamps arrive and
keeps the requested position until the first fragment request. It disables
interstitial playback on these playlists to prevent a second start.

- Holding MediaSource open through a one-to-four-segment refresh requested
  segment three before the fix. The rebuilt worker served segment zero
  first, the red frame and cue at 7.330 s, then 879 Hz on Play.
- Both normal and paced series runs passed with real headless libmpv and
  Chromium. The delayed fallback also held at 7.330 s with French audio
  and subtitles. Watch and Listen seeks, replay, retry, track changes
  and cleanup passed. Adaptive video decoded 960 → 480 → 960 px without
  waiting. Typechecking, 166 web tests and the separate web suite passed.
- All 12 cleanup audits passed on the interrupted full run. That run
  did not reach the last web suite or complete Phase 7.

## Cycle 198: let WebKit use the full video area

On a 1,400 px viewport WebKit fetched the opening high-quality segment
but displayed 480 px frames for the entire movie. Its video element
could shrink to match the lower resolution. Native HLS now fills the
available area and preserves aspect ratio. The element reverts on stop
so other players retain their layout. At 820 px the track menu shrinks
to keep Close on the same row.

- The native HLS suite sends real segments through a loopback connection
  at 13.5, 0.9 and 5.1 Mbps, with both renditions complete. The worker's
  cache and cross-origin headers pass through. Two runs decoded 960 →
  480 → 960 px at 0/22/56 and 0/24/52 s. Both kept a 1,368 × 807 px
  video area, reached 99.9 seconds without stalls or seeks and closed
  the only job. The test checks presented frames and element dimensions.
- WebKit chooses when to switch. Some trials after an unthrottled stream
  or with a growing playlist stayed low through the end. The suite
  measures bandwidth before unthrottled probes. A separate run after
  the error recovery tests also passed. Verify growing-stream recovery
  separately. These results cover macOS WebKit, not physical receivers.
- WebKit can expose the live edge before startup. The opening check now
  requires the first 300 ms to have played. The delayed open, seek,
  native failure recovery, real headless mpv, Chromium soundtrack,
  typecheck, 166 web tests and cleanup passed. Reviewed WebKit playback,
  Chromium captions and Retry in both themes at 390/820/1280/1920 px.

## Cycle 199: stop retrying silent audio

An encrypted MP3 was back in analysis scratch during Phase 6. The
worker had decoded the whole track and found no audio above the R128
gate. It recorded no gain but reported an error, scheduling another
download after 30 seconds. The regression showed the first job queued
again with the silence error.

The worker now records a completed analysis with no gain for silence
and clips too short to measure. Open, decode and meter errors still
reach the retry queue without recording a completed measurement.
Callers requiring a numeric measurement still get an error for silence.

- The encrypted MP3, PDF and large MP4 test passed twice (41.22 and
  38.15 seconds). The MP3 finished in one attempt with no gain, the
  missing-analysis sweep enqueued zero jobs, and scratch was empty.
  The test now fails on directory read errors too.
- Five loudness tests, including a 100 ms tone, invalid input and
  cancellation, passed. Live MinIO playlist, restart, rescan and
  removal tests and all 16 launch and renewal tests passed. Clippy
  with warnings denied and both cleanup audits passed.

## Cycle 200: recover abandoned analysis copies

A forced stop while probing a film uploaded through the web client to
encrypted MinIO left all 380,122 plaintext bytes on disk after restart.
The worker now holds a locked ownership file while it uses a copy.
Startup checks the identity and file name and acquires the lock before
removing an abandoned copy. Normal cleanup removes the copy first.
Older unmarked files cannot be attributed safely and are left alone.

- The Phase 7 recovery suite kills the standalone worker while the probe
  has the decrypted MP4 open. With external PostgreSQL, restart removed
  the abandoned copy, requeued the probe, found both soundtracks and
  returned the same bytes from the encrypted source. Scratch contained
  only the unrelated file and symlink. Tests also protected active locks,
  another worker's copies and symlinks in place of either file.
- The full recovery suite passed, including the one-minute idle timeout
  at 60.19 seconds and four playable streams after cache eviction.
  Ten MinIO-backed ingestion, removal, comics and playlist tests, worker
  Clippy with warnings denied and cleanup passed.

## Cycle 201: recover a managed database port collision

On `724dabe` an embedded PostgreSQL process exited with status 1 before
an upload test began. A concurrent repeat failed during a different
test. The original PostgreSQL logs were no longer available. Forcing
a bind collision reproduced the same exit, though the original cause
remains unknown.

The worker now checks a per-launch identifier on the database
connection before creating the Prism database. If another listener
takes the port, it tries again, up to three attempts total. It examines
only the new portion of the local startup log. Other exits point to
the log without copying potentially private text.

- A real PostgreSQL bind collision and a responding second cluster
  each recovered in two attempts. The worker kept the owner session.
  The second cluster logged the identity query and no database creation.
  Persistent contention stopped at three attempts. An unrelated fatal
  error stopped at one attempt and its private detail stayed local.
- Interrupted initialization, all four embedded lifecycle tests, four
  consecutive runs of the 16 MinIO upload access tests, database Clippy
  with warnings denied and cleanup passed. Repeat integrated acceptance.

## Cycle 202: resume native HLS at the start of the replacement

The unfiltered run on `1aa1b0a` passed Phases 1–6 and Phase 7 through
mpv. Watch then stayed at zero for eight seconds after Play, despite
nine decodable fragments. A growing playlist with six fragments
reproduced the mismatch. WebKit reported zero while buffering from
six seconds. Skipping the seek alone jumped to six seconds on Play.

Native media playlists now specify a precise zero start relative to
the conversion. The master and bearer routes are unchanged. Watch
and Listen leave a matching position alone unless the buffered range
shows a later opening. A conversion starting on an earlier keyframe
still seeks to the requested file time.

- Two WebKit runs each tested the normal retry and a playlist held
  at six fragments until Play. Both resumed at file time 7.330 s at
  1.25× with French captions, 640 px video and 880 Hz audio. The normal
  retry displayed the red test frame. The growing stream fetched segment
  zero first. Neither sought again. Removing the hint in a separate
  test caused one correcting seek. All ten native timing jobs closed.
- A 100 s movie sometimes stayed at 480 px after a bandwidth drop.
  With one fragment available the paced stream also stayed low.
  Acceptance now provides three minutes of video and still requires
  recovery before 100 s. At 13.5 → 0.9 → 5.1 Mbps, WebKit displayed
  960 → 480 → 960 px at 0/22/56 s on finished playlists and 0/18/54 s
  during conversion with six fragments ready. Both ended at 179.906 s
  without stalls or seeks. This covers macOS WebKit. Switch timing
  remains the receiver’s decision.
- Linked relay renewal, reconnect and revocation, Chromium capped retry
  on disk and MinIO, adaptive playback, real headless mpv, 17 worker
  playback tests and worker Clippy passed. Chromium displayed 960 →
  480 → 960 px at 0/10/40 s. Typecheck, package tests, builds and
  fixture cleanup passed. The worker crate's existing formatting
  differences remain unchanged.
- The 21,200-item Watch, Listen and Read home p95s were 112.1, 119.0
  and 34.0 ms, down from 116.9, 248.9 and 55.1 ms in the previous
  integrated run. They remain above the earlier baseline. Investigate
  the variation separately.

## Cycle 203: test HLS completion without racing FFmpeg

On `89993de` Phase 7 stopped in the lost segment test. The test
appended a premature end marker to a five-fragment playlist. FFmpeg
replaced it with six fragments before the read. Neither response
contained an end marker, so the byte comparison was testing two
different snapshots.

The completion test now serves the same FFmpeg playlist from a verified
replay and a job held before its first input packet. Only the replay
includes the final marker. The test checks the exact response bytes
and unchanged file on disk. A separate live conversion waits for
the second fragment to appear in the playlist before damaging it.
Removal and one-byte truncation both prevented replay and released
the input, scratch and conversion slot. Worker behavior is unchanged.

- All 16 lifecycle tests passed in 12 consecutive eight-thread runs.
  All 45 transcode tests, strict crate Clippy and cleanup passed.
- The preceding integrated run passed both 438-test workspace runs.
  Browser room drift peaked at 70 ms on reconnect and 64 ms after
  a 1.24 s encrypted stall. Identification had 364 correct with TMDB
  and 360 correct plus four missing years without a key. Both modes
  had zero wrong, unexpected Pending or missing items.

## Cycle 204: keep unfinished books and podcasts in reach

Listen took the 20 latest unfinished items before separating categories. With 20
newer songs the browser lost both resume shelves. With 21 unfinished
episodes a child lost their book. The worker now keeps the 20 newest
eligible items per kind, ordered by recency across the response. Existing
clients still get track progress. Music still shows recent playlists.

- A restricted profile saw the newest 20 permitted unfinished episodes
  and the older book at 13 s. Completed, reset and restricted items stayed
  out. The main profile saw only its own song.
- After 20 newer songs another browser resumed the book at 10.078 s
  (4.078 s into part two, 662 Hz) and the podcast at 5.363 s (545 Hz).
  Full Phase 7 Listen, 13 worker tests, strict worker Clippy and cleanup passed.
- Three alternating runs per build on 21,200 items gave median Listen
  p50s of 143.2 and 145.4 ms and median p95s of 228.3 and 186.9 ms.
  The new responses carried more titles. Host load varied substantially.

The unfiltered chain on `85f4e6a` passed Phases 1–7, including both
workspace runs, native builds, real mpv, both PostgreSQL modes, relay,
MinIO and all 12 cleanup audits. WebKit switched down and back up at
18 and 54 s during conversion without a stall or seek. Direct encrypted
audio renewed at 280.5 s with 5,440,816 MinIO bytes and zero worker
or relay media bytes. Room drift peaked at 108 ms on reconnect and
55 ms after a 1.423 s encrypted stall. Identification was 364 correct
with TMDB and 360 plus four missing years without it. Neither mode
had wrong, unexpectedly Pending or missing items.

## Cycle 205: keep the reading position inside a PDF page

Scrolling offline queued no progress. A second browser with the shelf
already open got a percentage but kept the old page. Profile-scoped
progress events and stale-write replies now carry the saved locator
into cached book lists. PDF scroll uses the fraction of the document
above the viewport. Old end-of-page values open at the top. Reopening
a saved page leaves the original timestamp alone.

- In Chromium a page-two bookmark and a note on selected text exported
  offline and synced once each. A second browser resumed 320 px down
  the page, kept that spot through zoom and rapid window resizing,
  turned to the top of page three and jumped back to the highlighted
  text. A stale offline scroll could not reverse the newer page turn.
- Phase 2 web read an encrypted PDF directly from MinIO with zero
  worker media bytes. Phase 3 web synced the selection rectangle
  and exported EPUB, PDF and audio notes. Phase 7 PDF, offline notes
  and Read passed with the embedded worker.
- Five protocol tests, three worker integration tests, strict Clippy
  for both crates, API regeneration and parity, workspace typecheck,
  tests (477 Vitest plus desktop), build and cleanup passed. This
  covers a disconnection during reading, not a cold offline launch.

## Cycle 206: recover interrupted PDF reads

An HTTP 503 left PDF.js waiting for a missing range. A failed, short
or stalled read now shows a message without the storage URL and offers
Retry at the same page with a fresh session. Closing cancels pending
reads. During startup Prism owns the parser worker so it can stop it
without an uncaught rejection. Direct ranged PDFs render on the page
canvas. The extra decrypted cache holds up to 2 MiB or one larger chunk.

- A passive raw PDF and an encrypted Import All upload both recovered
  after a 503 on opening page two and a one-byte truncation on page
  three. The two retries and opening used 32 raw and 29 encrypted MinIO
  ranges, about 2.17 MB per 3.15 MB file, with no worker stream requests.
  Closing during an unanswered read cancelled it. Leaving it unanswered
  showed the error within 15 s. Both parser workers exited.
- PDF.js inspects page descriptions up front. A test with one per
  64 KiB range read the whole file. The partial-read test uses larger
  pages to measure which page content the reader actually needs.
- Reviewed Retry at 390, 820, 1280 and 1920 px in both themes. Switched
  low-contrast red text to the regular foreground and a primary action.
  Web and player typechecks and 338 tests, embedded build, Phase 7 PDF,
  relay EPUB/PDF/CBZ, Phase 2 web and cleanup passed.

## Cycle 207: return to a spoken bookmark on another device

A Chromium client paused in the second file of a two-part book and in
a podcast, disconnected, added and edited bookmarks, exported Markdown
and closed Now Playing. After reconnect the worker had one bookmark per
title. Both matched the media clock at 10,000 ms and 5,000 ms.

After resetting resume to one second and restarting the worker, another
browser exported identical Markdown, including the second chapter title.
Enter jumped to the correct paused positions and opened the second book
file. Playback measured 662 Hz and 545 Hz. The new Phase 7 audio notes
test, Listen, offline notes, PDF and the cleanup audit passed. This tests
a connection loss in an open browser. Cold offline launch remains separate.

## Cycle 208: select a whole folder in Import All

Add folder opens the system directory chooser. Review keeps the folder
and nested paths visible, even for identical filenames. Dotfiles and
dot directories in a folder selection never reach the name probe.
The file picker still accepts individual selections. If destinations
refresh while a chooser is open the selection survives. Upload still
requires a writable target.

The filename probe used to lock a guessed podcast title and skip the
show and episode lookup. Automatically recognized podcast paths now go
through normal ingest. Manual selections still pass their chosen match.

- Chromium opened the chooser with Enter and started upload by touch.
  Five files under one folder reached encrypted MinIO with no uploads
  before review. Two had the same leaf name. All five decrypted to the
  original bytes. A rescan kept their identities. The worker recovered
  episode 12 of Night Signals and both parts of the audiobook. Offline
  bookmarks played correctly in a second browser after worker restart.
- Reviewed actions and rows at 390, 820, 1280 and 1920 px in both themes.
  Fixed warning contrast and a Remove action 34 px beyond a 320 px window.
  Checked all controls at seven widths from 320 to 1920 px.
- Workspace typechecks, 224 UI and web tests, the embedded build, Phase 2
  web, Phase 7 web, mixed relay imports, folder playback and cleanup passed.
  This covers the browser picker. Native desktop and mobile pickers still
  need device checks.
- Both full identification runs matched every cell in the
  [Cycle 192 table](#cycle-192-mixed-imports-through-a-linked-relay)
  before and after this change. TMDB scored 364 correct, keyless 360
  correct with four missing movie years. No wrong, missing or unexpected
  Pending results. Each snapshot had one collection grouping job queued.

## Cycle 209: drop a directory tree into Upload

The browser reads every batch of directory entries before staging the
selection. If a read fails, the user can try again without sorting out
a partial batch. Leaving the profile stops the walk. A missed file drop
keeps Prism open. The desktop webview uses HTML drag and drop so the same
queue can handle the files without a separate native path API.

- Chromium dropped a folder of 103 visible files and a separate file.
  Previously zero rows appeared. Now all 104 paths reached review.
  Only the two approved files reached disk, with the same leaf name,
  distinct contents and their own paths. A missed drop and a hidden-only
  folder made no probe requests.
- Workspace typechecks, 172 web tests including a failed read and
  cancellation, embedded build, desktop library build and test, Phase 7
  web, folder and relay imports and cleanup passed. Actual Finder and
  Explorer drops onto packaged desktop windows remain unverified.

## Cycle 210: fit a PDF to the reading area

The phone default used 60% of the PDF's width and overflowed even on
the 390 px fixture. Phones now open at Fit width. Larger screens keep
the 125% default. Page size offers Fit width, Fit page and 100%. Zoom
buttons switch to manual size. Fit uses the content rectangle inside
the reading pane and the actual dimensions of the visible pages.

When the window becomes narrow, a spread becomes one page and the
arrows move one page at a time. The last spread completes the book
without a redundant turn. Its left page remains the saved location.

- Chromium and WebKit passed keyboard and touch changes at 320, 390,
  820, 1280 and 1920 px, including notes, the final spread, completion
  and shrinking back to one page. Reviewed the size menu in both
  themes at 390, 820, 1280 and 1920 px. Unit tests cover different
  page orientations in one spread.
- Workspace typechecks, 344 web and player tests, the embedded build,
  Phase 7 PDF including offline positions and both MinIO retry paths,
  Phases 2 and 3 web and the cleanup audit passed.

## Cycle 211: navigate a PDF by section, page or thumbnail

The page count was plain text. It now opens a page field and the
document outline. Internal destinations can be nested, named or point
partway down a page. Broken destinations leave the reader in place.
Previews render in groups of six and cancel rendering on dismissal.

- Chromium and WebKit followed an offset on page 2 and a named
  destination on page 7, rejected an invalid page, ignored an external
  link, painted all six previews, selected page 4 by touch and returned
  keyboard focus on Escape. Reviewed both themes at 390, 820, 1280 and
  1920 px.
- From a fresh open on page 3 through painting six previews and selecting
  a page, raw MinIO read 1,969,894 of 3,149,541 bytes (page 5). Encrypted
  MinIO read 2,167,728 of 3,151,072 bytes (via the outline to page 7,
  then page 9). Neither requested worker media.
- Workspace typechecks, 175 web tests, the embedded worker build, Phase 7
  PDF, Phases 2 and 3 web and the cleanup audits passed.

## Cycle 212: play short HLS conversions

A 375 ms movie returned HTTP 500 with disk advice on `a4a4c09`.
FFmpeg exited successfully but rounded the target duration to zero
and wrote a master with no variants. This reproduced through 500 ms.
For complete single-fragment clips with that zero target, the worker
now sets a one-second target and keeps the exact media duration.
It fills a header-only master with the measured bandwidth of each
quality after validating both. Incomplete output still fails.

- On local disk and MinIO, FFmpeg decoded the selected 440 Hz track
  with both H.264/AAC and VP9/Opus. At a 2 Mbps cap the top qualities
  stayed below 1.34 Mbps. The single 900 kbps conversion stayed below
  520 kbps. WebKit and Chromium Watch each reported nine frames at end.
- Through a bandwidth drop and recovery WebKit switched 960 → 480 → 960
  at 24 and 56 s for a completed stream and 18 and 54 s during conversion.
  Neither stalled or sought in 180 s. Chromium switched at 10 and 40 s
  without stalling. After both qualities exceeded the cap, retry resumed
  paused at 4.245 s and 1.25×.
- All 46 transcode tests, strict crate Clippy, native HLS, adaptive
  playback and limits, the local and MinIO encoder suites requiring
  VideoToolbox, and the cleanup audits passed.

## Cycle 213: recover from a full transcode volume

If the disk filled before a job opened, the worker returned the OS
error number and generic directory advice. It now distinguishes a
full disk or file limit, missing write access and a bad path. Each
new conversion tries the configured location again.

- On macOS the recovery suite now fills a private 16 MiB HFS+ image.
  After 16,371,712 bytes the filesystem returned ENOSPC. Two attempts
  failed with storage advice and no paths or tokens. Direct playback
  returned the original bytes. A read-only directory gave permission
  advice and a file in the path gave path advice.
- Filling the image after the first segment stopped the conversion.
  The dashboard and refused native and authenticated links agreed on
  the failure. The scratch directory emptied. After space was freed
  the same worker reused its only slot and decoded 440 Hz.
- Both volume runs ejected the test image. The recovery suite, all 46
  transcode tests, strict crate Clippy and cleanup audits passed.

## Cycle 214: load libmpv dependencies in macOS test windows

On `6998a87` the unskipped run passed the first six phases, upgrades,
restore and headless mpv. The hidden window failed to load libass because
a system shell launching Cargo cleared the dynamic library search path.
With `PRISM_TEST_LIBMPV_PATH` set to an absolute path, desktop examples
now use the same linker search path as the tests. Phase 7 runs the window
without setting a fallback path. The app binary has no test search path.

- With both DYLD library path variables unset, the window rendered AVC,
  HEVC, AV1, embedded PGS and timed subtitles on a playlist starting at
  20.834 s. Both headless tests and strict desktop Clippy passed.
- With an empty fallback path the player bridge saved 29.021 s at 1.25×
  and released all five jobs. Tray close preserved 3,778,541 range bytes.
  The mpv suite, tray restart, quit and both cleanup audits passed.
- The earlier run seeded 21,200 titles. Home p95 was 36.8 ms for Watch,
  66.9 ms for Listen and 18.8 ms for Read. Identification matched 364
  with TMDB and 360 without, with four missing years and no wrong matches.

## Cycle 215: use VideoToolbox for capped adaptive H.264

On `8f936e9` a 2 Mbps limit always launched libx264 even with
VideoToolbox selected. Automatic on macOS and explicit VideoToolbox now
try hardware for adaptive H.264. Before publishing the stream, the worker
checks both opening fragments against the cap. If either exceeds it, the
worker clears the attempt and retries once in software in the same slot.
After publication, existing per-fragment enforcement stays in effect.
Single-quality capped video stays on software. Standalone VideoToolbox
tests exceeded 64 kbps on a 24 fps clip and 500 kbps on noisy 60 fps input.

- Run the Cycle 75 local and MinIO commands requiring VideoToolbox.
  Automatic and explicit hardware peaked at 1,306,136 and 530,654 bps
  for the high and low qualities, including sound and fMP4. FFmpeg
  decoded each segment independently after a 6.25 s seek. Both qualities
  kept the selected 440 Hz track and matching frame times.
- A noisy 1080p60 source exceeded a 5 Mbps limit in hardware. The worker
  retried in software and delivered 440 Hz at both qualities. The higher
  one peaked at 4,070,772 bps. Separate tests padded the first high
  fragment of a growing playlist and the first low fragment of a finished
  playlist. Each triggered exactly one retry and a matching dashboard reason.
- WebKit switched 960 → 480 → 960 at 32 and 58 s on finished output and
  26 and 58 s on growing output. Neither 180 s run stalled or sought.
  Chromium switched at 10 and 40 s without stalls. All ten native
  sessions closed with a one-slot limit.
- All 46 transcode tests, strict crate Clippy, workspace typechecks, 175
  web tests, web and embedded worker builds, Admin, HDR, adaptive,
  bitrate retry, output limit and cleanup checks passed. Reviewed the
  updated Admin dialog in both themes at 390, 820, 1280 and 1920 px.

## Cycle 216: finish moving a paused queue during a stalled refresh

On `4ec63ad` the source stopped and the destination reached 30.766 s,
but the dialog still showed Moving after 20 seconds. A list refresh
after the first denied session could block the next move's confirmation.
Separately, when readiness reports never succeeded, the 15-second timer
aborted the request but left the dialog waiting for a report forever.

Confirmation now requests current players directly with the move's
cancellation signal. It closes as soon as the source disappears. Timeout
before readiness clears only the staged queue. If a release was attempted,
the destination keeps its paused queue so the owner can check both devices.

- Both regressions failed before the fix. In the two-browser player suite
  a stalled destination timed out, denial kept the source paused and
  retry succeeded with the previous list reply still withheld. After
  that late reply and two more heartbeats the destination was paused
  at 30.525 s with Repeat All. Play and Next produced 293 and 580 Hz.
- Workspace typechecks, 175 web tests, the web and embedded worker builds,
  six worker player tests and all 11 suites from players through web
  passed with clean audits. Linked Listen renewed at 280.5 s with
  5,440,816 MinIO bytes and 2,358 control body bytes. Neither worker nor
  relay carried media bytes.

## Cycle 217: keep fixed EPUB pages and their highlights together

On a 390 px phone viewport a map label filled the 342 px text column
starting at x=24. Its stylesheet was missing. The reader now follows
the package layout and individual spine overrides, inlines local CSS
and assets, and scales the page and its highlights together. The label
started at x=177.9 in Chromium and WebKit. Opening Contents on the last
page used to count eight pages for a three-page book. Both imports
reported three after the fix.

- Reviewed 390, 820, 1280 and 1920 px in both themes. Tested resize,
  notes, keyboard links, touch search, Contents, highlighting, scrolling
  and Previous. Neither publisher scripts nor external image requests
  ran. The parser tests cover EPUB 2 resolution, SVG viewBox, EPUB 3
  overrides, stylesheet-relative images and invalid dimensions.
- A second browser resumed page three after a worker restart with
  direct raw and encrypted MinIO reads and no worker stream requests.
  Profile privacy, offline notes, revoked access and series tests passed.
  Workspace typechecks, tests (171 player, 175 web), builds, generated
  API check and the cleanup audit passed.

## Cycle 218: resume a passage inside a long chapter

A passage 106 px below the top of a desktop reader reopened 3,600 px
down on a phone. The reader saved only the chapter. It now saves a
point CFI on scroll and falls back to a fraction of the chapter where
there is no text. A layout change restores the position without
writing a new timestamp. Explicit page turns still save immediately.

- A second browser already on the shelf opened the passage at 95.5 px
  in Chromium and 125 px in WebKit. Larger text, continuous scrolling,
  a wider window and the notes panel kept it visible. An older offline
  scroll could not overwrite the second client's page turn in either engine.
- Workspace typechecks, 175 web tests, 171 player tests, the embedded build,
  13 browser runs for EPUB, PDF, private reading and offline notes, and
  the cleanup audit passed. PDF and EPUB share the older-position fallback.

## Cycle 219: distinguish a buffered seek from a new conversion

On `b21add2` the 26.5 s seek started a second VP9 session. With paced
input, after seven seconds of playback the browser had ten seconds and
both renditions had twelve. The second request started at 26,500 ms.
Seeking after only the requested fragment arrived stalled at 28.012 s.

The comparison now measures the time until the browser has the target
and one two-second refresh interval buffered. Direct playback seeks
immediately by range. Each path still requires one session, a red target
frame, the selected tone, no stalls, playback to the end and cleanup.

- Direct, remux, stereo and VP9 first frames took 696/545/446/563 ms.
  HLS buffer waits took 9/9/13 ms. Seeks took 35/7/12/8 ms. No frames
  dropped. VP9 reached 10.71×, 459.4 MiB peak RSS and 7.61 MiB scratch.
  A new paced run waited 12.924 s and sought in 12 ms at 1.51×.
- All 12 suites from playback performance through web passed across two
  batches. The far-seek suite timed out once waiting for the third key's
  response. Seven focused traces and the unchanged full seek suite then
  reached 22.332 s. The timeout remains unexplained. Linked Listen read
  5,440,816 MinIO bytes with zero worker and relay media bytes. All
  cleanup audits passed.

## Cycle 220: keep a book open when the sign-in token refreshes

Access tokens last 15 minutes. On `4ddf53f` the refresh after that
downloaded an open EPUB again and moved the reader from chapter two back
to chapter one, where the book was opened. A PDF opened a second session.
A CBZ on the worker's disk stopped with `Range read failed (401)` and a CBR
showed broken pages, because both kept the first token. Closing an EPUB
left its download running, before the reply and partway through.

Readers now fetch worker files through the client, which shares one
refresh between reads and repeats the refused one. They no longer reload
when the token changes. Closing a book, switching profile or losing the
session aborts its reads. Local PDFs use the same range reader as S3.
CBR and CB7 pages load as blobs and are freed with the other distant pages.

- The new `run_phase7_reader_session_e2e.py` rejects the old token as the
  worker does after expiry, with a real refresh. All six local scenarios
  failed before the fix. Chromium and WebKit then kept an EPUB passage at
  105 px with its highlight and counted seven pages once, kept a PDF's
  scroll offset and read seven more pages, and showed 11 CBZ and 6 CBR pages.
  Raw and encrypted MinIO passed with no worker media requests.
- With Chromium limited to 512 KiB/s, closing a 6 MiB EPUB stopped the
  transfer under 300 KB from the worker, raw S3 and encrypted S3. A late reply
  did not affect the next book. A profile switch in another tab and a
  revoked session closed the reader and cancelled the download.

## Cycle 221: stop the worker during a probe or previews

Stopping the worker waited for the running job. Preview images for a 70 s
clip held it for 39 s, long enough for a service manager or `docker stop`
to kill it. Only loudness and online jobs could be interrupted.

Shutdown now interrupts any job, ends its FFmpeg and puts it back in the
queue. Jobs already had to run again from the start after a crash.
`worker_shutdown.py` holds FFprobe and then the preview FFmpeg open. The old
build passed the 10 s limit. The worker now stopped in 179 and 37 ms, and a
restart finished both with one film and the original file unchanged.

## Cycle 222: keep playing when the sign-in token refreshes

On `a0e3a36` a film played from the worker's disk went back to the position
where it was opened every 15 minutes. At 6.03 s a refresh restarted it at 0.
A conversion stopped and a new one began, and a song reloaded in the middle.
Both players treated a new access token as a new source, and the media URL
carried the old token, so later range requests would have failed anyway.
Earlier long-play checks ran for up to 180 seconds and never met a refresh.

Direct sessions now include `native_stream_url`, the private file link that
relay clients already used. Watch, Listen, mpv and the Apple TV player hold
it for the whole file, and hls.js reads conversions from their private link.
A token change no longer reopens either player. `stream_url` is unchanged
for older apps, and a new app falls back to it on an older worker.

The first version kept the links in memory. A film that used to survive a
quick worker restart then stopped with a lost connection. Migration `0027`
stores a digest of each direct link. A profile switch deletes the link in
its own transaction, and every read still checks the current permissions.

- `run_phase7_long_play_e2e.py` restarts the worker with real 10 s tokens.
  The old web client failed all four cases. Now a 70 s film, a conversion
  and a song each played past two refreshes in Chromium and WebKit with
  one session, no rewind and no stalled clock sample. The film then sought
  to 64 s, the queue moved on, and libmpv ran from 9.4 to 34.7 s on one load.
- An open film kept its session through a worker restart in both browsers
  and sought to data it had not read yet.
- A Rust test reads the link after a refresh and checks that another session
  ID, a profile switch and back, a removed grant, sign-out and 12 hours each
  end it. It does not work as an account token.

**Quiet tests.** Playwright's WebKit has no mute option and played fixture
tones on the host's speakers. The shared launcher now keeps every player
natively muted. Web Audio can still measure an ordinary file. Native HLS
bypasses Web Audio, so an element must never be unmuted to measure it.

## Cycle 223: keep an Apple TV signed in

The Apple TV app saved its refresh token and never used it. Every request
failed with 401 from 15 minutes after sign-in, including after a relaunch.
Home, details and playback now share one login that refreshes itself. It
saves each new pair before using it, since the worker signs a device out if
an old refresh token is replayed. Leaving a screen does not abandon a refresh,
an outage keeps the login, and a revoked one returns to the code screen.

- Muted macOS AVPlayer played a conversion and an original file past 21 s
  with 10 s tokens and one session each, then sought back. Two Home requests
  after expiry shared one refresh. A relaunch used the saved pair, and Home
  returned 401 after sign-out.
- Three unit tests cover shared, abandoned and refused refreshes. The app
  built for tvOS, signed in by code and loaded Home in a headless simulator.
  Playback on a physical Apple TV still needs a check.

## Cycle 224: recover a lost page without closing the book

One HTTP 503 while a comic read two pages ahead replaced the whole reader
with `Range read failed (503)`, including the page on screen. Going back did
not help. An EPUB showed a raw status and had no Retry, and one that stopped
answering said Loading forever. Only the PDF reader could recover.

A comic page that can't be read now affects only itself. It shows Retry when
the reader is on it, and a lost read-ahead is tried again when its page comes
up. EPUB and comic opens share the PDF reader's message and Retry. A damaged
EPUB still says what is wrong and offers no Retry. Worker, raw S3 and local
decryptor reads now give up after 10 seconds of silence, as encrypted S3
reads did, and a range that ends early is an error.

- The first version of this change requested a lost page in a tight loop,
  because the reading session hook returned a new object on every render.
  The hook is stable now and the test caps requests at four per page turn.
- Chromium and WebKit reopened a CBZ and a CBR after a 503, read past a lost
  read-ahead and recovered a page in place. An EPUB opened after a 503 and
  then a silent download, whose request was cancelled. The same CBZ and EPUB
  steps passed on raw and encrypted MinIO without worker media requests.
- Reviewed the three error states at 390, 820, 1280 and 1920 px in both
  themes. Player tests cover silence before headers and mid-body, an early
  end, an HTTP error and leaving the reader.

## Cycle 225: continue a conversion after a long pause

The worker clears a conversion that nobody reads for 15 minutes. On `1de3f7e`
with a one-minute timeout, pressing Play then failed three ways. hls.js stopped
with "This stream ended" while 31 s were still buffered. WebKit's own HLS
player played out its buffer and reported a 70 s film as finished at 54 s,
which starts Up Next. A seek or speed change there set its clock and length
to zero, which could overwrite the saved position. mpv skipped the missing
segments and ended a 300 s film at 16 s.

A cleared conversion now answers `410` with `transcode_expired`. A stopped
one still answers `404`. On 410, or 401 after a worker restart, Watch and
Listen open a new conversion at the same position with the same track and
speed. Native WebKit asks the worker on resuming after 50 s, on an early end
and on a stall with under 10 s buffered. mpv asks on an early end. Playback is not held up by the
question, and a paused player never opens a conversion by itself.

- The first version reopened a paused native recording because WebKit also
  reports stalls while paused. The test now waits 12 s with nothing playing
  and requires no conversion to exist.
- With 10 s access tokens, a film and a 15-minute recording resumed from a
  long pause in Chromium, WebKit with hls.js and native WebKit. After a worker
  restart the original film kept its session and conversions reopened, with no
  false end. libmpv continued at 15.938 s and stayed stopped after an admin stop.
- The adaptive test began to fail in some runs and looked like an effect of
  this change. In ten alternating runs the previous client stayed at 960 px in
  four of five and the new one in one of five. Since Cycle 215 VideoToolbox
  writes the high quality at about 600 kbps, so 900 kbps no longer forces a
  switch. The test now limits the connection to 600 kbps.
- mpv pauses itself at that false end, and most runs of the first version
  reopened the film paused because of it. The player now ignores that pause until it has an answer.
- Transcode tests cover expiry and stop. Player tests cover an early end that
  was real, one that was not and a viewer who presses Play before the answer.
  The recovery suite checks both status codes.

## Cycle 226: continue a conversion after a long pause on Apple TV

AVPlayer plays what it has buffered, then stalls or fails without saying that
the worker cleared the stream. The TV app could only show an error and Close.
It now asks the worker when playback resumes after 50 s, on a stall and on a
failure. After `410` or `401` it opens a new conversion of the same file at
the last position. A stopped stream still ends with the error.

- Muted macOS AVPlayer paused a conversion at 4.001 s for 85 s against a
  one-minute timeout. The session did not change while paused and its
  playlist answered `410`. Play continued in a new session from the same file.
  The resume, skip, token refresh and sign-in checks of Cycles 196 and 223
  passed in the same run. The app built for tvOS and loaded Home in a
  headless simulator. A physical Apple TV still needs a check.

## Cycle 227: keep two tabs signed in

Tabs share one saved login, but each kept its own copy in memory. Once the
access token ran out, the second tab to refresh sent a refresh token that was
already used. The worker takes that for theft and signs the device out, so two
tabs lost their playback after 15 minutes. A tab with an old copy could also
save it over the new one, and could no longer decrypt the relay credential.

A tab now takes over what another one saved, and only one tab refreshes at a
time. Browsers offer locks on secure pages only, so on a plain LAN address
the tabs claim the turn in local storage. A tab also follows a sign-out, a new
sign-in or a change of server in another tab. The worker's rules are unchanged.

- With 10 s access tokens, a film played in one tab and music in another. The
  previous client got `200, 200, 200, 401, 401` for its refreshes and landed on
  sign-in. The new one stayed signed in across two or three refreshes in
  Chromium and WebKit, with and without locks, then signed out and in together.
- With the worker reachable only over the relay, a tab opened before a refresh
  loaded a title. The previous client could not open its credential.
- Store tests cover refreshes at the same moment, a tab that slept through
  two, an account edit from an old tab and storage that can't be written.

## Cycle 228: wait for a slow managed database

At a load of 350 the worker gave up with "embedded postgres did not become
ready in time" while PostgreSQL was running. Each attempt to connect had
500 ms, and all of them together 20 s. After a power cut, replaying the log on
a slow disk can take longer than that too. The worker now gives a connection
10 s and the database ten minutes. If PostgreSQL exits, the wait still ends at
once with its reason.

- `embedded_lifecycle_test` makes PostgreSQL wait one second before it answers
  a connection. The previous code failed with the same message after 30 s. The
  new one started, and the other four lifecycle tests passed.

## Cycle 229: search by artist, author, narrator and show

Search read titles and overviews only and returned the 50 newest matches. A
band, writer or narrator found nothing, and an exact title could lose its
place to 50 newer partial ones. A query now also matches those people and an
episode's show. The exact title comes first, then titles that start with the
query, then people, then the rest. Accents and curly quotes no longer matter.

- Library access and profile limits apply before the 50 are counted. A show's
  name finds its episodes only for profiles that may see the show.
- In Chromium, the search dialog found the same titles by artist, author and
  narrator, and a kids profile found none of the restricted ones. It was
  checked at 390 px in dark and at 1280 px in light.
- Migration 0028 adds indexes without rewriting a table.

## Cycle 230: finish long titles at their end

Each player decided for itself when a title was finished. Listen used 95 %, so
a 20-hour audiobook left Continue listening with an hour to go, and the next
offline sync removed its download. Search, movie cards and Listen also started
a finished title where it had ended, so a film opened at its credits.

The worker now decides. An audiobook or podcast episode is finished with a
minute left, or 5 % of an episode shorter than 20 minutes, counted over the
whole book. Films and episodes stay at 92 % and songs at 95 %. A finished title
starts at 0:00 wherever Play is pressed. Migration 0028 reopens audiobooks and
podcasts that the old rule had closed with more than a minute left.

## Cycle 231: recover films on Apple TV

In muted AVPlayer runs a plain file recovered by itself from a 15 s outage, but
stayed frozen after 30 s or a refused link, without an error. A growing
conversion recovered after about 20 s and failed after about 30 s. The app now
asks the worker for up to a minute, then reopens the film at its last position,
at most once without progress. A failure that arrives during a status check is
no longer dropped, and a paused film stays paused when its conversion reopens.

- Nine new `swift test` cases cover this. Eight fail on the old code.
- Not tried on an Apple TV or a simulator. Files played directly from S3 have
  no recovery test.

## Cycle 232: end every media tool with the worker

ffprobe, the intro detector's FFmpeg and the encoder check outlived a worker
that was stopped while they ran. They now end with it. On Linux the worker
stopped 63 ms into a probe and 65 ms into previews. The old code left ffprobe
running in the same test.

## Cycle 233: open books from slow disks and cloud folders

The worker read a whole file into memory before it answered. A slow disk or a
cloud download then ran into the reader's 10 s limit. Replies now start at once
and stream in 256 KiB pieces from disk and 1 MiB pieces from S3, also for
casting, and reading stops when the client leaves.

- `file_streaming_test` holds a book's reader back. The old code answered 500.
- Six open 50 MB downloads had grown the worker by 309 MB on GitHub's Linux
  runner. With streaming they grew it by 4 to 10 MB on a Mac.
- The EPUB, PDF and comic readers wait for a file that is still in the cloud
  and show "Downloading from the cloud…". Detecting a real iCloud placeholder
  was not tested. Through the relay, a cloud download longer than 30 s still
  fails the first time.

## Cycle 234: finish imports after an outage

A file stopped at "Failed to fetch" when the connection dropped and waited for
Retry. Two such files held both upload slots, so the batch stood still. An
upload also expired 24 hours after its start while it was still progressing.

Import now shows **Waiting for connection**, retries by itself and continues
after the last confirmed part. Only a refusal asks for Retry, and that file
gives up its slot meanwhile. Progress moves the expiry. `POST /uploads` takes
an optional `upload_id`, so a lost reply no longer reserves a second name.

- With the worker and MinIO cut off for 60 s in the middle of an encrypted and
  a folder batch, both finished 1.4 s after reconnecting. Each confirmed its 7
  parts once, and all six files matched byte for byte. The previous client
  stopped in the same test with the third file still queued.
- Eleven of the 17 `uploadFile.test.ts` cases fail on the old code.

## Cycle 235: open encrypted files at a plain address

Browsers offer encryption only on secure pages. At an address such as
`http://nas:8420` small encrypted EPUBs, PDFs, comics, songs and videos failed,
and all such browsers shared one device ID. The worker now decrypts whenever
the browser can't, and each browser gets its own ID. An encrypted import says
that it needs HTTPS or the desktop app instead of failing.

- All five kinds failed before and now play or open through the worker, with no
  reads from MinIO. On a secure page the same five still come directly from
  MinIO, with nothing through the worker.

## Cycle 236: reach every title in a large library

Shows and video podcasts stopped at the 30 newest, Read at 100 books, and Songs
and Browse's other lists at 1,000. TV mode stopped at 120 movies and 30 shows,
and the Apple TV app at 30 of each. These lists now load more as you scroll,
in a stable order.

- On 21,200 seeded items, `library_pages_test` walked every page of ten lists
  and found each visible title once, for the main profile and a PG child.
- In Chromium, Shows, Read and Songs scrolled to the last of 430, 450 and 1,250
  titles. TV mode reached the last show by remote, at 2.4 to 3.9 ms per key
  press, and a child's list ended at 369 shows with none rated R.
- Query plans caught a shelf that read 7,200 songs to show 60. It reads 60.

## Cycle 237: keep your place in a show

A finished episode left Home without a next one, and a show's page always
opened on its first season. Home now has **Up next** with each show's next
unfinished episode, across seasons. A show's page and TV mode open on that
season and episode, and TV mode has the same countdown as the web player.

- `up_next_test` skips specials and missing files and applies profile and
  library limits. Both of its tests fail on the old code.
- In Chromium, web and TV mode followed a show past a special into season 2.
- The Up next query fell from 177 to 12 ms on 21,200 items.
- The countdown still picks the next episode in order, even if its file is
  missing.

## Cycle 238: read large PDFs in the installed apps

The desktop and phone apps load the interface from another origin than the
worker's. They could not read `Content-Range`, so a PDF or comic too large to
load at once had no known length and did not open. The worker now exposes that
header. With an older worker the reader asks for the length another way.

- `reader_session` opened an EPUB, a PDF and a comic from another origin in
  Chromium and WebKit, with and without the header.

## Cycle 239: find new files automatically

Nothing read the "watch" setting, so new files waited until someone pressed
Scan. Storage is now scanned when the worker starts, once an hour, and for a
local folder also when something in it changes. A copy counts as finished once
its files kept their size for five seconds. Admin chooses the interval per
storage, or scans on request only.

- `auto_scan_test` found a new file, waited for a slow copy to finish, scanned
  a returning folder and left storage alone that is set to manual, on disk and
  on MinIO.
- Migration 0029 turns this on for existing S3 storage, which the app always
  saved with the setting off.

## Cycle 240: reconnect a player that lost its stream

A file's link lasts 12 hours, a restarted worker forgets its conversions, and a
network can be away for longer than a player's buffer. Chromium then stopped
with an error. WebKit reported nothing: it froze when its buffer ran out, or
never finished a seek. mpv takes data it can't fetch for the end of the film,
so an outage counted the film as watched.

Watch, Listen and mpv now ask the worker for up to a minute, then reopen the
stream where it was. A seek made meanwhile keeps its target. A paused
conversion reopens only on Play or a seek, because a new one would encode for
nobody. A second loss at the same place within two minutes shows the error. If
the worker still serves a file that mpv can't play, the browser player takes
over at once, as before.

- With expired links and the worker stopped for 45 s, a film, a song and
  conversions played on in Chromium and WebKit, including WebKit's own HLS
  player.
- mpv played on at 30.0 s after its link had expired and at 53.4 s after 45 s
  without the worker. Before, it stopped or reopened the film paused, because
  mpv reports the end before it confirms Play.
- A conversion paused before a two-minute sleep stayed closed until Play.

## Cycle 241: follow renamed files and hide deleted ones

Scans never noticed that a file was gone. A renamed film became a second, dead
version of itself, and a renamed song a second song. A file with the same size
and modification time or ETag is now the same title under a new name, if
exactly one is gone and one is new. Titles without a file leave the lists and
return with their progress when the file does.

- `missing_files_test` renames a film and a song and keeps their IDs, progress
  and playlist entry. It deletes the film's default version, then the last one,
  removes a show's only season, adds another and brings everything back.
- An empty folder hides nothing, because it is more likely an unmounted drive.
- Renames on encrypted storage are not followed.

## Cycle 242: show captions stored inside video files

The browser player and Cast listed only separate subtitle files. SRT,
`mov_text`, WebVTT and ASS tracks inside a film showed in desktop mpv alone.
Sessions and Cast links now list them too. The worker reads the chosen track
out as WebVTT, once for everyone who asks, two at a time and apart from
conversions. It stops when nobody waits, and keeps the text in a small cache.

- `embedded_subtitles_test` covers names, flags, access and damaged tracks.
- On raw and encrypted MinIO, two viewers cost one read of the film in 512 KiB
  steps. A replaced file was read again, a cached track was not.
- `series` shows such a track in Chromium and WebKit. WebKit lists an MP4's own
  tracks, so Watch uses those instead of adding them twice.
- Conversions no longer pick up a caption track by accident. Nothing read it,
  and a damaged one ended the conversion.

## Cycle 243: keep a new conversion from running dry

A converted film starts on its first segment. hls.js looked for the second one
a whole segment later, just as its buffer ran out. The worker now lets hls.js
ask for a segment before it is ready, and answers when it is. It holds at most
four such requests per conversion, for nine seconds at most, and none through
the relay, which carries one request at a time.

- `lifecycle` tests hold a request until the next segment, answer a fifth one at
  once, and end all of them when the conversion stops, fails or shuts down.
- WebKit's own player did not start at 1.25x with such a playlist, so only
  hls.js gets it.

## Cycle 244: keep the Mac awake

Nothing in the desktop app told macOS that it was busy. The display could turn
off during an mpv film, and the Mac could go to sleep while a TV streamed from
it. mpv now holds the display while it plays, not while it is paused. The app
holds the computer while its worker serves media, receives an upload or hears
from a player, and for five minutes after that. Background jobs don't count,
because they go on after a sleep. Closing the lid still puts the Mac to sleep.

- `mpv_headless` asks `pmset` with real libmpv: nothing held while paused, the
  display held during playback, nothing after closing.
- `dashboard_test` counts streaming as use, and browsing the library not.
- Windows and Linux follow their own power settings.

## Cycle 245: cast an album, a series and a long evening

A cast ended with its title. An album stopped after one song, and Next played
on the phone. When a paused conversion was cleared, or a link reached its four
hours, the TV stopped for good. Google's player also goes back to 0:00 at the
end of a film, which could be saved as its position.

The next song, part or episode now goes to the TV in the same session, and the
session closes when the queue ends. If the TV loses its stream, the app makes a
new link where it was and keeps trying for a minute. Play, Pause, Next and the
timeline in the mini player work the TV and show its position.

- The new `cast` suite replaces Google's sender SDK and a TV that reads the
  real links over HTTP. An album played song by song and closed the session.
  With an expired link and two failed attempts the TV went on at 4.1 s. A film
  paused until the worker had cleared it went on at 17.3 s in a new conversion,
  and the next episode followed at 0:00.
- Not tried on a Chromecast.

## Cycle 246: play songs and books the browser can't decode

Watch converts a file when the browser has no decoder for it. Listen stopped
with an error, for example for AAC in Chromium builds without it. It now asks
for a conversion too, at the same position. While the worker is away, the mini
player says "Reconnecting…" instead of nothing.

- A two-hour AAC audiobook resumed at 1:55:12, was finished at its end, started
  over from the top, and resumed at one hour when left there.
- With the worker silent for a minute, WebKit's Listen showed "Reconnecting…",
  then offered Play to retry.

## Cycle 247: never lose a write to a cancelled request

When a request is dropped at the moment its transaction starts, sqlx 0.8
returns the connection to the pool and forgets that the transaction is open.
The next requests on that connection then wrote into a transaction nobody
commits, and the worker reported them as saved. Once one of those statements
failed, playback stopped with "current transaction is aborted". The pool now
closes such a connection instead of reusing it.

- `cancelled_transaction_test` drops a request after one to eight steps of
  starting its transaction, then writes through every idle connection. The old
  code lost a write after two steps. All of them survive now.
- The long audiobook test on a busy host showed the error first.

## Cycle 248: play downloads without the worker

Every player and reader asked the worker for a session before it looked at the
device, so a downloaded book did not open on a plane. Nothing listed what was
downloaded either, and only files on encrypted S3 could be. The apps now keep
the details of each title they hold. If the worker doesn't answer within four
seconds, players and readers open the copy on the device, and a Downloads page
replaces pages that can't load. Places reached offline are sent later.

The worker seals ordinary files on their way out in the format the apps already
decrypt, check and resume. The key belongs to that version of the file and is
derived, not stored.

- `sealed_download_test` downloads local and plain MinIO files whole, from any
  byte and again later, and compares them with the originals. A replaced file
  gets another key, and one of another size is refused.
- The new `downloads` suite synced five files of an ordinary library to a
  stand-in for the app's file store, stopped the worker and played a song, the
  next one, an episode from 4 s and a book from the list. After a restart of the
  app the episode went on at 20.5 s and the book at its chapter. The worker got
  both places when it came back. Chromium and WebKit.
- Not tried on a phone. CBR and CB7 comics still need the worker.

## Cycle 249: test on a busy host and on our own runner

Time limits that only stop a hang failed whole runs on a loaded Mac. They are
now longer. Limits that are part of a test stay as they were. GitHub Actions
run TypeScript, Clippy, the Rust tests and the browser suites on our own Linux
machine, and the desktop, worker and Swift tests on macOS. `run_suites.py` runs
the browser suites side by side, each with its own data and cleanup audit, and
names the checks that need macOS.

## Cycle 250: albums without pauses, and repeat one

The browser and app player opened each song only after the last one had ended. In
Chromium, a tone cut into three songs had 69 to 75 ms of silence at each cut. Now a
second player opens the next song ten seconds early and takes over as the current
one runs out. Three runs in a row measured 0 to 3 ms of silence and 11 ms of both
songs in Chromium. In WebKit it was 3 to 29 ms and up to 64 ms. WebKit needs a head
start of 0.46 s, because it runs ahead of its own clock when Prism evens out
loudness. Without that, as in the desktop and phone apps, only its clock could be
measured. A song that needs converting still opens when it is due.

Repeat one never started a song over: it stopped at the end while the bar still
showed it playing. It starts over in both engines now. The suite also covers a
pause and a seek with the next song ready, and turning repeat off near the end.

## Cycle 251: download the next episodes, not the specials

The offline rule **Next episodes** began with the first unfinished episode in
order. Season 0 comes first, so a phone downloaded specials. It also went back to
an unwatched first season and planned episodes whose file was gone. It now starts
where Up Next does: at the last episode if it is only partly watched, else after
it. `offline_test` covers a show left in its second season, with a special, a
missing file and a finished season.

The worker also finds PostgreSQL 18, after 14 to 17, because 18 can't open a
database that an older version made.

## Cycle 252: use several servers from one app

The plan asks for a switch between workers with separate tokens and relay keys.
The app kept one login, so visiting another server meant signing out and typing
the password again on the way back. The account menu now has **Add a server** and
lists the logins this device holds elsewhere. Switching waits for a token refresh
under way, takes every open tab along and keeps the relay key of the login it
leaves. Signing out ends the current login only.

Another login opens without a password, so kids and limited profiles don't see
them, not even after signing out. A phone keeps downloads from one server at a
time and asks before it removes them. The new `servers` suite uses two real
workers, two tabs and a kids profile. The phone question has not been tried on a
device.

## Cycle 253: finish phone uploads in the background

The plan promises uploads that go on when a phone locks. Native code for it was
there, but nothing used it, and it could only send one whole file to one address.
Import ran in the page, which phones stop in the background. Now the page reserves
the upload and hands the file to the app through the app's local server. The app
sends the parts, seals them for encrypted storage, finishes the upload and retries
by itself, with its own session. Import finds these uploads again after a restart.

- `uploads` reserves an 11 MB, a chunk-aligned and an empty file on local, plain
  S3 and encrypted S3 storage. The Swift and Kotlin code sent them in 1 MB and
  5 MB parts, starting again from disk after every part. Every byte matched.
- In Chromium and WebKit, with a stand-in for the app, Import handed over two
  files and was closed. Opened again, it showed one as done and offered Retry for
  the other, which a full disk had stopped.
- Both apps build. Whether iOS and Android keep an upload alive in the background
  needs a phone.

## Cycle 254: continue video podcasts in Watch

A video podcast that was left partway showed under Continue in neither tab. Watch
listed films and episodes only, Listen only audio. Watch now lists it, and
`finished_test` checks that it leaves the row at its end.

## Cycle 255: use less data on a phone

The plan offers a lower bitrate on the road, and the worker can convert to one.
Only an admin could set it, for a whole account or profile. Settings now has
**Streaming quality** for Watch (8, 4 or 1.5 Mbps) and Listen (256 or 128 kbps).
It belongs to the device and counts from the next title.

The new `quality` suite set 1.5 Mbps and 128 kbps, reloaded and played a film
and a FLAC song in Chromium and WebKit. No segment of a second or more went over
the limit, and the song kept its pitch. Back on Original, the file itself played.

## Cycle 256: build the Apple player and find PostgreSQL 18

The Swift compiler on the macOS runner resolved the loopback server's
`listener` to a local variable declared later. The locked read now names
`self.listener` explicitly. The native core suite passed locally with five skips.

For the database check, the test processes could see PostgreSQL 18.6 but
couldn't read the installed 17 binaries. With no PostgreSQL directory in PATH
and no `PRISM_PG_BIN_DIR`, Prism created version 18 clusters. The embedded
database integration test reopened the saved data and all five lifecycle tests
passed. The cluster's `PG_VERSION` confirmed the selected version in both runs.

## Cycle 257: decode both adaptive HLS renditions

FFmpeg 9.1 reported a corrupt packet on an unselected audio stream when the
test decoded only the first video and audio from the master playlist. Both
child playlists decoded independently. The test now decodes every video and
audio stream together and keeps `-xerror`. All five encoding tests passed with
FFmpeg 8.1.2 and 9.1.

## Cycle 258: ignore late mpv events when changing files

In 7 of 80 rapid replacements, libmpv reported the old file's two-second
position after accepting a request to open the next file paused at 200 ms.
The desktop player now waits for the requested playlist entry's start event
before accepting file events. Pause and shutdown still work during the wait.

The headless regression sends an old start, position and end before the new
entry starts. It failed on the old player and passed with the fix. Real mpv
reported no stale positions in 320 replacements, including 80 at the same URL.

## Cycle 259: download CBR and CB7 comics

The worker packs the scanned pages of RAR and 7z comics into an uncompressed
ZIP for the installed reader. It leaves the source alone. New scans save page
sizes so the plan can calculate the download size without fetching the archive. For
older scans and ZIP64 the worker measures the finished ZIP. The ZIP shares
the six-hour page cache, and its sealing key depends on the source object
and the actual ZIP bytes. CBZ files keep their usual download path.

- Local and encrypted MinIO tests covered both formats, old scans, exact and
  undersized budgets, a renewed grant and a resumed range. Every page matched.
- WebKit rejected a cover Blob in IndexedDB and lost the whole title. New
  downloads store cover bytes and their media type. Existing Blob covers work.
- The downloads suite used the app's file-store stand-in in Chromium and
  WebKit. With the worker stopped, both showed the manga cover, opened the
  right-to-left CBR and turned a page. Both reopened on page two after an
  offline restart and sent that position back when the worker returned.
  Physical phone storage and background sync still need a device.

## Cycle 260: count helpers in the test directory

The unskipped run on `b70c72f` passed Phases 1–6 and their cleanup audits.
Phase 7.1 missed the HLS helper. The process detector matched a working
directory below the fixture root but missed the root itself. The same check
missed FFmpeg there. It now matches either the exact root or a path under it.

The focused run detected both processes. All 820 requests for the embedded
app returned the same page during a concurrent build. Success, deliberate
failure and interruption each cleaned up their own resources and left the
sibling worker, database, files, MinIO, volume and network intact.

## Cycle 261: keep saved servers private after a restricted sign-out

A child who signed out couldn't see the other saved servers, but signing in
as another member made the previous account's logins available. The app now
keeps those shortcuts private until the previous account signs back in to
the same worker. An unrestricted sign-out still offers the other servers.
This controls switching within Prism. People who share a computer and need
separate access to browser storage should use separate OS or browser profiles.

The switch dialog also offers **Use account password** for profiles with a
PIN. The worker already accepted either. Switching methods clears the input
and any error. Leaving a restricted profile for the main one still requires
the account password.

- The account test failed before the fix. All 265 web tests, type checking,
  the web build and the worker's profile and collection test passed.
- With two workers and two tabs, Chromium and WebKit both rejected a wrong
  PIN and accepted a valid PIN or the account password. After a kids profile
  signed out, a different member saw no shortcut even after a reload. The
  original account could return to the saved server.

## Cycle 262: keep the Linux build for the cache step

On `223fb13`, Linux CI spent 46 minutes on Clippy. The job reached its
90-minute limit while building the test executables. Cleanup then raced
ongoing compiler writes. Even after a successful build, `git clean` removed
the target directory before the cache action could save the dependencies.

Both Linux workflows now build in the runner's job-specific temporary
directory. A link keeps the usual paths available to the tests. A disposable
Cargo build verified that cleanup removes the link while the build remains
readable for the cache action. The runner clears its temporary directory
after the job. The Linux CI job allows three hours for a cold build. Individual
test limits are unchanged.

A cold run then found a micromamba executable left in the runner's home
directory. Both the binary and its environment now live under the job's
temporary directory. On the next push Linux installed the tools and reached
Clippy. The macOS job passed.

## Cycle 263: show bitmap subtitles on a paused frame

The unskipped run on `223fb13` passed Phases 1–6, restart and recovery,
the catalog probe, uploads, PostgreSQL upgrades and restores, authorization
and headless playback. It stopped at the macOS window. With the PGS track
selected at 2.5 seconds the frame stayed blue for 30 seconds.

The player now decodes the current frame again when a viewer enables an
embedded bitmap track while paused. Local files use the same seekable
packet cache as network streams. Without it a seek during the track switch
could discard the keyframe and signal the end of the film.

- In repeated hidden-window trials the bitmap failed to appear within
  800 ms in 10 of 20 attempts with libmpv 0.42 and 4 of 20 with
  IINA's library. After the fix all 50 attempts with each library showed it.
- The window test now switches the track off and back on at 2.5 seconds.
  Both libraries showed blue, green, blue and green at that position,
  cleared the cue at 3.5 seconds and restored it on rewind. H.264, HEVC,
  AV1, ASS, offset HLS, resize, replay and surface removal also passed.
- Desktop Clippy and both headless tests passed. Closing the tray window
  preserved 3,776,907 bytes and the 440 Hz tone. Restart, login at startup
  and quit passed in a temporary home.

## Cycle 264: measure the opening soundtrack on FFmpeg 9

On the mpv remux starting at 20.834 seconds, FFmpeg 9.1 returned success
with no audio in the 0.2–1.2 second measurement window. Its first decoded
audio timestamp was 10.375 seconds when the test discarded the video.
FFmpeg 8.1.2 read the opening audio on the same stream.

The native HLS check now decodes the interleaved video as well as the audio
through 1.2 seconds. It still requires error-free decoding, exactly 48,000
samples and the selected tone within 3 Hz. Both FFmpeg versions measured
440 Hz. The player saved 29.042 seconds at 1.25× and stopped all five jobs.
WebKit played adaptive video at 880 Hz and audio alone at 440 Hz. The
VideoToolbox suites on disk and MinIO, native failure recovery and the
cleanup audit passed.

## Cycle 265: wait for the initial file probes

Linux CI caught two tests reading a scan too early. Tracks appear in the
catalog before the worker finishes identifying them. The identification
test could still see a track in Pending. The rescan test could mark a file
as failed while its probe was still running, so the next scan correctly
declined to queue a duplicate.

Both tests now share the probe completion check from the source attachment
suite. They still check the actual catalog, Pending and rescan results.
In disposable PostgreSQL databases, delaying the Ready update by 1.8 seconds
and the job completion update by 2.5 seconds reproduced both failures.
With the same delays both tests passed. The rescan case took 7.19 seconds
after previously reaching its 60-second timeout. All three identification
and six removal tests passed without injected delays. No matching rules
changed.

## Cycle 266: keep reading after a brief S3 stall

A slow book download ended with a truncated response on Linux CI. Holding
back the next range on a local S3 stand-in reproduced it. The SDK ended the
read after 5.92 seconds, while the reader allows ten seconds of silence.
The worker now uses a ten-second stall grace period for S3 range reads.
Upload settings are unchanged.

The regression keeps the reader connected while storage pauses for seven
seconds. Before the fix the download ended early. Afterwards both raw and
encrypted reads returned every byte, crossed range boundaries and stopped
when the reader disconnected. A mismatched file salt still failed before
the download started. Six concurrent 50 MiB local downloads grew resident
memory by 12,400 KiB.
The storage and worker tests passed strict Clippy.

## Cycle 267: optional biometric unlock for a profile PIN

A phone can remember a PIN after the worker accepts it. Each use asks for
biometrics again and sends the PIN to the worker for the usual profile check.
The account password is never saved. Anyone enrolled on the phone can use the
shortcut, so it starts off and the dialog explains who can use it.

Each sign-in and profile gets a separate entry. iOS uses a device-only Keychain
item bound to the current biometric enrollment. Android uses a Keystore key
requiring authentication for each operation and binds the encrypted PIN to the
login and profile. Neither store is available through the background credential
methods. Capacitor bridge logging is off even for debug builds to keep PINs out
of the logs. Signing out or switching servers removes saved PINs.

- With two live workers, Chromium and WebKit both rejected an incorrect PIN
  before saving and an outdated PIN after reading. Cancelling, forgetting,
  losing biometrics and failing to save all left manual entry available.
  A result delivered after closing and reopening the dialog did nothing.
  A fresh login did not reuse the old entry. The phone store and prompt were
  simulated. The Capacitor sign-out test also verified cleanup after an audio
  service error.
- TypeScript, the web build, 474 player, mobile adapter and web tests, both
  phone builds and 68 Android JVM tests passed. Seven live Android tests
  require their separate fixtures. On real phones, verify fresh prompts,
  biometric lockout, enrollment changes, PIN and password fallback, and
  deletion on sign-out.

## Cycle 268: keep a damaged video damaged through reconnect

The alternate audio test replaced only the first media response with bad
bytes. In the fifth traced run the worker's one-byte availability check
also lost its connection. Watch reopened the file at 7.33 seconds, got the
original healthy video and resumed correctly. The test waited 30 seconds
for an error that no longer applied. Dropping that check on purpose
reproduced the timeout.

The test now drops the first check and serves the damaged file through
exactly one automatic reconnect. It requires a decode error, then restores
the file before the viewer presses Retry. Six consecutive runs restored
the original audio track, red frame and French captions at 7.33 seconds.
All six also released the conversion opened while the viewer was closing
the player. The cleanup audit passed. Playback code is unchanged.

## Cycle 269: phone controls for Watch and Watch Together

On a phone bridge double, Listen registered one listener and sent the
song title. Watch and Watch Together had no listener or title. Both now
use the same video commands as the browser. A room checks permissions on
each command. Closing a room or losing its connection clears Now Playing
and retires the listener. Timed skips replace track buttons during video.

Android kept the paused notification after the service stopped. A
Robolectric test reproduced this. Clearing playback now cancels the
detached notification and ignores a late Play command. Both phone apps
discard late artwork after clearing the player.

- Two Chromium clients and a real worker exercised the Capacitor bridge
  with simulated OS events. A guest couldn't play or seek until the host
  opened controls. Both paused at 12.5 seconds, skipped to 15.5 seconds
  and resumed together. Closing Watch restored the same song paused.
  Commands from the old video and room listeners had no effect.
- The complete player suite and the delayed car login test passed, as
  did both cleanup audits, typechecking, 474 player, web and mobile adapter
  tests, both phone builds and 69 Android JVM tests. This covers the WebView
  player. Physical lock screens, headsets and independent native video clocks
  still need device tests.

## Cycle 270: wait for the attachment scan and local book probes

Linux ran about 28 tests together, many with their own database, worker
and media tools. With four tests at a time, nextest reported one slow
test instead of twelve. All four previous failures passed. Three different
tests failed in that run.

- Delaying the attachment scan reproduced the Pending failure. The scan
  could repair a simulated older worker's metadata entry before the test
  inspected it. The test now waits for that source's scan to finish before
  writing the older entry. It still requires a rescan to repair the entry.
- Delaying one PDF probe reproduced three ISBN searches instead of two.
  The test now adds the books after disabling online matching and finishing
  the attachment scan. It waits for all three probes before enabling
  matching. With the same delays both tests passed and the provider saw
  exactly two searches.
- A separate ISBN test received HTTP 500 during account setup. The cause
  is unknown. The harness now reports the API error on failure and keeps
  successful responses containing tokens out of the log.

All 13 online matching and Pending tests passed locally, as did strict
Clippy for both targets. Identification and provider behavior are unchanged.

## Cycle 271: bound encrypted seeks on phones

Asking for the last 32 bytes of an 18-chunk file exposed two problems.
When storage ignored Range, Swift buffered the full object and Kotlin
skipped through it. Both accepted a partial reply claiming the file had
grown by a byte.

Both loopback readers now check the returned offsets and total, limit
the body as it arrives, and allow a whole-file reply only for encrypted
objects up to 1 MiB. A larger file needs range support. A denied request
can still renew its link once. Downloads to the offline vault are unchanged.

On macOS Swift and the Android JVM, a valid tail seek returned the exact
32 bytes. The ignored range, wrong total and extra byte without a declared
length each produced HTTP 502. Small whole-file replies still decrypted.
70 Swift and 70 JVM tests passed. Five Swift and seven Android tests need
separate live fixtures. Physical phone playback remains unverified.

## Cycle 272: stream open-ended desktop seeks

For an open-ended seek from byte 123 into a synthetic movie, the
desktop decryptor asked for all 2,294,429 bytes after the encrypted
header in one request. Even a cached copy was read into one buffer.

The desktop now reads up to 16 encrypted chunks at a time and streams
cached files from disk. It checks the first window before sending
success, rejects incorrect storage ranges and lengths, and keeps signed
URLs out of error responses. The test held back the second window until
the player received bytes from the first. Three consecutive requests
covered the encrypted payload once and the plaintext matched through
EOF. Ignored ranges, extra bytes and a refusal all returned HTTP 502.

Strict desktop Clippy, five desktop smoke tests with MinIO, both
headless mpv tests and the cleanup audit passed. The encrypted mpv
bridge test uses a stand-in. Real libmpv decoded HEVC, AV1 and MKV.

## Cycle 273: recover from an audio decoder rejecting a file

WebKit rejected the second song before it could play. FFmpeg 9 chose
the number of samples left in the first block after the cut, giving the
three tracks blocks of 1,024, 72 and 144 samples. FFmpeg 8 used 4,608
throughout. Setting that size explicitly produced identical decoded PCM
on both versions.

A separate 72-sample FLAC still failed to play. Listen now drops the
rejected audio codec for one retry at the current position. This applies
to a decoder error on a direct audio file. WebKit reported error 3, then
played the same track through one HLS conversion. FFmpeg measured 441 Hz.
Stop released the job.

The gapless test kept its original silence and overlap limits. The final
focused run measured 0 ms of silence and 5 ms of overlap in Chromium,
3 ms and 75 ms in WebKit. The full Listen suite, cleanup audit, web build,
typecheck and 474 web, mobile adapter and player tests passed.

## Cycle 274: retire native stream URLs on close

The phone and desktop bridges registered a new loopback URL on each
open or renewal. Closing playback or a book left its key and URL with
the decryptor. A delayed registration could also return a usable URL
after close. Both cases failed in the phone adapter test.

Watch, Listen, mpv and all three readers now tie each registration to
their existing cancellation signal. Closing the page also releases the
URLs. A late registration gets removed before the caller can use it.
Deleting one URL leaves other readers alone.

- The desktop server stopped an open read while storage held back the
  second window. A retired URL returned 404 even with the full file in
  the offline cache. A new URL still read the cached range. Desktop
  replies now prohibit caching, as the phone replies already did.
- Strict desktop Clippy, five desktop smoke tests with MinIO, both
  headless mpv tests, 476 TypeScript tests, typechecking, the web and
  phone builds, and 70 Android JVM tests passed. The shared adapter
  tests use a phone bridge double. Seven JVM tests require live fixtures.
- Chromium and WebKit passed the downloads suite and cleanup audit.
  After an offline restart the episode resumed at 20.5 seconds, the book
  at its chapter and the comic on page two. All three positions synced
  when the worker returned.

## Cycle 275: keep database checkpoints in the original cluster

Linux CI found a leftover PID file after a rename. The run did not
capture the database log. Repeating the rename on PostgreSQL 17 and 18
on Linux and macOS exposed a crash even when the PID file disappeared.
The checkpointer reopened `global/pg_control` at the old path. If that
path existed again it could overwrite a different file. On Linux a
nine-byte marker there grew to 8,192 bytes.

Prism now starts PostgreSQL inside its cluster and uses the process's
working directory on Linux with procfs or the directory's file ID on
supported Mac volumes. Other systems use the ordinary directory path.
The worker still signals only its own child and leaves PostgreSQL in
charge of the PID file. The cleanup audit also checks the working
directory of managed PostgreSQL processes.

- In a Linux container, PostgreSQL 17 completed 25 shutdowns after
  renames. Both versions preserved the marker through a forced checkpoint
  and shutdown.
- On macOS all six lifecycle tests passed with each version. Restart
  reported a clean shutdown and read the committed row. The managed
  database integration test and strict Clippy for `prism-db` passed.
- The rebuilt worker recovered from interrupted initialization and
  port collisions without writing to a competing cluster. The process
  audit found exactly the worker and its database while running and
  neither after shutdown.

## Cycle 276: share one iOS listener at startup

On macOS, 16 concurrent starts of the iOS loopback server returned 16
different ports. An early URL could point to a different port from the
one used to unregister it. A failed registration on a stopped server
also kept its reader alive.

Playback and uploads now wait for the same listener. Stopping it clears
the registrations and pending starts. Late callbacks from a previous
listener cannot change the new port. A failed registration leaves no
reader behind.

- Ten repeat runs each got one port, read the first 16 decrypted bytes
  and received 404 for the previous token on the restarted server.
- The failed registration released the reader. 72 Swift tests passed.
  Five more need the Phase 5 and 7 live fixtures. The headless iOS build
  passed. A physical phone has yet to be tested.

## Cycle 277: recover a seek on an expired worker file

WebKit stopped at 40.442 seconds after a seek to 40. It advanced its
range requests by the length of each 82-byte error response and reported
progress even though the film stood still. The focused run counted
27,770 denied media requests and no new playback session.

Native file links now return the original failure status with no body
and prohibit caching. With just that change WebKit recovered, but still
made 4,942 denied reads before the stall timer fired. Watch and Listen
now ask for the same URL's headers alongside an unbuffered seek after
playback has started. The seek does not wait. Buffered seeks make no
extra request. An expired link reopens at the requested position.
A denial still stops playback.

- The first WebKit trace reopened at 40,000 ms after one denied HEAD.
  It and two more WebKit runs recorded zero denied film reads.
  Chromium reopened after one denied read. All three repeat trials
  recovered after the worker went away for 45 seconds, including the
  song, the conversion and WebKit's native HLS player where applicable.
- TypeScript checks, all 267 web tests, strict worker Clippy, 18 launch
  and renewal tests with MinIO and the focused cleanup audits passed.
  The regressions cover empty error bodies, buffered and rapid seeks,
  revoked access and a response arriving after the player closes.

## Cycle 278: handle shutdown from the first HTTP response

The port-conflict test saw a nonzero exit after a successful startup
with managed PostgreSQL. It now reports the trial and exit code. The
original run did not record either, and 36 ordinary stops passed.

Holding the worker's first log write exposed a shutdown race twice.
The server already answered HTTP, but SIGTERM killed it with exit
code -15. The standalone worker now listens for shutdown before it
starts the server and keeps the same signal receiver after startup.

- With the log pipe full, the rebuilt worker served its identity and
  handled SIGTERM cleanly against external PostgreSQL. Five more runs
  with managed PostgreSQL left no PID file or abnormal shutdown.
- Strict worker Clippy, both port-conflict cases, interrupted database
  initialization, probe and preview interruption, restart and cleanup
  passed. The original exit's cause remains unconfirmed.

## Cycle 279: keep the local player paused while casting

With its playlist delayed, Chromium started the next episode at zero
when the TV was already 1.5 seconds in. Delaying the TV's reply to the
first load also started both players. Disabling local autoplay during
the cast alone left a third problem. On Stop, the browser started
playing as soon as it sought to the TV's position.

Watch now disables autoplay while connecting and casting. When Stop
returns control to the browser, Watch cancels pending autoplay before
seeking to the TV's last position.

- The Cast suite holds the first local playlist until the receiver is
  playing and holds the receiver's reply until the browser can play.
  For the next episode it releases the local playlist after the TV
  takes over. Neither case produced a local playing event.
- The simulated receiver read real worker streams. It recovered from
  expiry at 4.0 seconds and a cleared conversion at 17.2 seconds.
  Stop left the browser paused at 1.75 seconds in episode two. Play
  continued locally. A physical Chromecast still needs testing.
- Web type checking, all 267 web tests, the embedded worker build,
  the focused Cast run and its cleanup audit passed.

## Cycle 280: let the Cast tests seed their own files

The test wrote an MP4 and inserted a row for it. If the new library's
first scan found the file between those steps, PostgreSQL rejected
the duplicate path. The three Cast tests now share a setup that waits
for the empty folder's attachment scan before writing any fixtures.

- In disposable databases, delaying the scan by one second and the
  fixture insert by three seconds reproduced the same unique constraint
  violation in all three tests. All three passed with the same delays
  after the change.
- Without the delays, the three Cast tests and five receiver tests
  passed with MinIO. Strict Clippy for the Cast test and the cleanup
  audits passed. The worker and the uniqueness constraint are unchanged.

## Cycle 281: keep the TV position while Cast connects

During the first load, Space could play a local copy alongside the TV.
Stopping before the next episode's load reply could lose the TV position.
Rewinding from the credits and stopping could bring back an old Up Next
countdown and start a different episode ten seconds later.

Watch now holds local playback controls, media keys and Up Next while
connecting. Stop uses the TV's estimated position for a pending load only
when the receiver reports the requested file. Returning from Cast clears
the old countdown, and rewinding locally also leaves the credits.

- With Chromium and a simulated receiver, Space left the browser paused.
  Rewinding returned to 4.25 seconds without Up Next. Stop before the TV
  replied returned to episode three at 2.25 seconds and saved that position.
- Web type checking, 267 web tests, the embedded worker build, Cast and
  series tests and cleanup passed. The series checks included Chromium,
  WebKit, soundtrack and caption choices, and advancing across seasons.
  Physical receivers still need testing.
- In the previous integrated run the adaptive test lost its browser
  target about 14 seconds into playback. The cause is unknown. The same
  build in isolation switched from 960 to 480 and back to 960 pixels,
  reaching 60.02 seconds without waiting.

## Cycle 282: verify saved settings while services are in use

- A local AcoustID server held the first fingerprint lookup open. Changing
  the key completed before the reply. Fresh lookups used the replacement
  key before and after a worker restart. Clearing it sent an empty client
  value to the configured local server, including after a second restart.
  The settings responses hid the key. The check used synthetic audio
  and made no requests to the public service.
- A member and a restricted profile on the admin account received 403 on
  both reading and changing relay settings. The relay kept its connection.
  After a worker restart, a linked device authenticated again and read
  its account through the relay without the admin resubmitting the secret.
  With the relay disabled the worker stayed disconnected after restart
  and the same route returned 503.
- The fingerprint integration test, strict Clippy for that test, both
  live relay settings cases and the cleanup audit passed.

## Cycle 283: open scanned and uploaded titles on a second client

Three new Phase 7 browser suites use a read-only local source and Import
All into a second, writable library. Each closes the first browser context,
restarts the worker on the same data and signs in on another device.
The tests also check that the original files in the scanned folder are
unchanged.

- Watch resumed two movies, two TV episodes and two video podcasts at
  their six saved positions from 4 through 9 seconds. Each playback
  opened the expected file and produced changing video frames.
- Read showed page 2 for the scanned PDF and CBZ and page 3 for the
  uploaded pair. The checks include the PDF text and the decoded image
  width unique to each comic page.
- Listen had over two seconds of progress on each song. Explicit Play
  requested the beginning on both devices. The second browser measured
  439 and 879 Hz in the first 0.14 seconds of each song.
- All three focused suites and their cleanup audit passed in Chromium.
  The admin guide now explains the offline comic ZIP budget, when a
  direct worker connection is needed and how interrupted downloads
  resume on phones or restart on desktop.

## Cycle 284: play a growing adaptive conversion through to the end

On a busy host the first playlist held two seconds of video. The encoder
took about two seconds to prepare each new segment. When bandwidth fell
from 5,000 to 850 kbps, one download took 4.06 seconds and playback froze
for 2.8 seconds before changing quality. With hls.js, a new adaptive stream
using two- or three-second segments now starts when the playlist offers
six seconds or finishes. This trades some startup time for a buffer.
Longer segments, single-quality streams and nonzero starts keep their
existing behavior.

A separate freeze occurred after a buffered seek to 26.5 seconds. The
last Opus packet extended the 36.008-second source to 36.020 seconds.
A late final playlist reset MediaSource to the shorter duration. Chromium
stayed in waiting at 36.008 seconds for over a minute. The worker's
reported file length now sets a minimum for the seek bar while the
conversion grows. It no longer cuts off the last packet.

- With FFmpeg paced, the first media request went from one available
  segment to three. One pair of runs heard audio at 6.94 and 9.26 seconds.
  On the final build the unpaced test started with four segments, heard
  879 Hz at 4.91 seconds, switched 960 → 480 → 960 and reached 60.020
  seconds without waiting. CPU availability varied between runs.
- The paced regression delivered the last playlist after all 18 segments
  had buffered. Playback ended at 36.020 seconds in one session. Filling
  the seek target took 8.93 seconds, then seeking took 22 ms. A four-second
  segment still started on its own at 1× and 1.25× without stalls.
- Type checking, 267 web tests, embedded worker build, adaptive playback,
  refusal of oversized segments, keyboard and far seeks, short clips in
  Chromium and WebKit, playback comparisons, catalog probe and cleanup
  passed. Rapid seeks reached 22.33 seconds paused on track 2 at 1.25×.

The same 36-second film played during rescans. Each path used one
session with zero stalls or dropped frames. CPU and RSS sample the
worker and its media processes. Seek time excludes waiting for HLS data.

| Path | First frame (ms) | Seek (ms) | CPU (s) | Peak RSS (MiB) | Scratch (MiB) | Media bytes |
|---|---:|---:|---:|---:|---:|---:|
| Direct | 690 | 23 | 0.27 | 79.5 | 0 | 10,799,408 |
| Remux | 444 | 6 | 0.28 | 80.9 | 7.82 | 8,196,052 |
| Convert audio | 441 | 10 | 0.33 | 109.6 | 8.35 | 8,759,865 |
| Adaptive VP9 at 6.32× | 1,479 | 11 | 11.09 | 454.7 | 7.61 | 5,623,829 |

On 21,200 items, Watch, Listen and Read home p95 measured 164, 159 and
70 ms in the integrated run and 51, 109 and 22 ms on a quieter repeat.
Listen previously reached 1,811 ms under heavy load. Catalog code was
unchanged. Host load and the random selection of 600 titles with
progress both vary, so these numbers cannot isolate a code change.

## Cycle 285: unfreeze the opening frame after a native HLS retry

On `837fe1d`, WebKit reported that the replacement was playing, but the
clock stayed at one microsecond for a minute. Holding the replacement
at three segments until Play reproduced the freeze at three microseconds
with over 16 seconds buffered. The player now seeks to 1 ms once if the
clock is still on the opening frame four seconds after playback starts.
It leaves paused video, active seeks and nonzero playlist targets alone.

- Three runs with three segments each needed one correction and played
  past three seconds. The ordinary retry and the six-segment case needed
  none. All five kept the 7.330 s file position, French captions, 640 px
  video, 1.25× speed and 880 Hz audio. No extra conversion opened.
- The direct seek test now checks the presented frame timestamp before
  sampling its red marker. WebKit reported 7.330 s while still presenting
  a black frame from 0.375 s. The requested frame followed at 7.292 s.
- Finished and growing playlists both switched from 960 to 480 px and
  back without stalls or seeks. They ended at 180.032 and 180.010 s.
  All ten conversions in the timing test closed on a single slot.
  Listen recovered 440 Hz audio, timed out a silent worker and cancelled
  a pending diagnostic on Stop.
- Web type checking, 269 unit tests, the embedded build, both focused
  browser suites and cleanup passed. The previous integrated run measured
  Watch, Listen and Read home p95 at 42, 80 and 19 ms on 21,200 items.

## Cycle 286: release the simulated download after the reader times out

The full run on `f623bc9` passed in 2 h 20 min. On a growing playlist
the ordinary WebKit retry and the three-segment case each recovered with
a single 1 ms seek. The six-segment case needed none. Both 180-second
adaptive runs finished without stalls or seeks. Rapid keyboard seeks
reached 22.332 s on track 2, paused at 1.25×.

Six deliberately silent EPUB requests left Playwright waiting for their
route handlers during browser shutdown. The test now releases each route
after it sees the reader cancel the request and show Retry. It still
requires the third attempt to open the book. A focused repeat passed
all six cases with zero callback exceptions, down from six. Chromium
and WebKit kept the passage, highlight and seven counted pages across
token refresh on local, raw MinIO and encrypted MinIO books. The cleanup
audit passed.

## Cycle 287: return the upload refusal before closing the connection

The iOS loopback server could reset the connection when it rejected a
large PUT. Reusing a one-time upload address lost the 404 on macOS with
URLSession error −1005. The server now sends the refusal immediately,
closes its sending side and discards in-flight bytes in 64 KiB windows
for at most one second. A rejected upload never enters the outbox.

- Eight simultaneous 3 MB requests to an address expecting one byte
  reproduced the lost connection. After the change, 50 consecutive
  runs each returned one 400 and seven 404s. No file was created.
- The Swift core passed 73 tests with five live tests reserved for their
  fixtures. The iOS simulator build and live Swift and Kotlin uploads
  passed. Three files matched byte for byte on disk and on both raw and
  encrypted MinIO after restarting the sender between parts. Chromium
  and WebKit also recovered a refused handoff with a phone bridge double.
- On `911308e` a separate run stopped when Chromium paused a song at
  6.24 s with 27.79 s buffered. Five traced repeats including two after
  direct and converted film playback played through two token refreshes
  and advanced the queue. The cause remains unknown. No playback or
  timing assertion changed.

## Cycle 288: start the TV player while a resumed remux is still growing

On `9994380` the long-pause check timed out at 4,000 ms after the old
conversion expired. A trace on the next run showed a new session ready
at 4,052 ms. AVPlayer waited to minimize stalls even with 15.96 seconds
loaded. It started moving only when the worker finished. The full minute
at 4,000 ms did not recur, so its cause is still uncertain. The timeout
now reports session replacement, readiness, rate, wait reason and buffer.

- The new live check starts 52 ms past a keyframe with FFmpeg paced at
  1.5×. On the previous player, reaching 1.5 seconds of playback took
  14.79 seconds and the playlist was complete. Resumed HLS items now ask
  AVPlayer to buffer six seconds ahead. It retains control of when to play.
  The same check took 6.76 seconds with the playlist still growing and
  one session.
- Muted macOS AVPlayer resumed at 4,029 ms after a two-minute pause.
  Direct and converted films each crossed two token refreshes. A second
  client read the 11-second skip on all three files. All nine recovery
  tests and the cleanup audit passed. A physical Apple TV remains untested.

## Cycle 289: observe the receiver link revocation before checking access

Phase 5 could block its own Cast revocation. The Python test polled the
worker for 20 seconds while Playwright still had to forward the browser's
DELETE. In a trace with the request delayed by 150 ms, Playwright forwarded
it as soon as polling ended. The worker replied 204 in 5 ms and the old
link returned 401.

Five Cast and four AirPlay checks now wait for the browser's DELETE
response, require 204 and immediately try the original link without
credentials. All nine returned 401 both with the delayed Cast requests
and at normal speed. Both cleanup audits passed. These are browser
tests with simulated receiver controls.

## Cycle 290: give each long playback test the whole film

The direct player had saved 24.507 s when the next test opened the
same film. Seeking to 8 s correctly requested a new conversion. The test
expected that position to be buffered. Seeding the same progress reproduced
both session requests at 24,507 and 8,000 ms.

Each independent scenario now clears the test film's progress before
opening it. The conversion test verifies that 8 s is inside a buffered
range and requires exactly one session from the start. With 24.507 s
saved beforehand, Chromium and WebKit both played past two token
refreshes and sought to 8 s on one session. The separate far seek opened
a replacement and decoded the red frame at 7.332 s. Rapid keyboard
seeks reached 22.332 s, paused on track 2 at 1.25×.

Both full focused suites and cleanup passed, including the 45-second
worker outage. The music queue advanced after two token refreshes in
both engines. Playback code is unchanged.

## Cycle 291: check the opening audio of a growing conversion

With six segments ready, FFmpeg 9.1 opened segment 3 of the film on
both qualities and the master playlist. Its first audio packet was at
6.037 s. FFmpeg exited successfully with zero samples in the 0.2–1.2 s
window. The first fragment of each quality decoded correctly on its own.

The test now tells FFmpeg to start at segment 0. All three playlists
gave 48,000 samples at 880 Hz with video decoding enabled. The delayed
start test records the first segment request and checks the tone while
WebKit checks the opening picture and captions. WebKit started at
0.262 s and released all ten conversions using one slot.

Headerless Watch and Listen played at 880 and 440 Hz. All three video
recovery cases, audio retry, Stop and cleanup passed. The worker and
players are unchanged.

## Cycle 292: release the opening segments as soon as they are ready

The adaptive VP9 path took 1,096 ms to show a frame in two full runs
and a traced comparison. When the first playlist listed one segment,
the worker held the next reply for 533 ms to collect more. By then seven
segments were available. The player needed three. In three isolated runs
with three already listed, playback started in 730–746 ms.

The worker now returns a reload for any of the first three segments
as soon as that segment appears. Later reloads keep the half-second
batch interval. The nine-second limit and four waiting requests per
conversion are unchanged. The regression failed on the old worker.
Formatting, Clippy, all 50 transcode tests and focused cleanup passed.

- Starting with one segment, the next replies took 57 and 107 ms.
  First frame took 730 ms in the trace and 797 ms on a separate run.
  All four playback paths showed 397 frames with no drops or stalls.
  The bandwidth test switched 960 → 480 → 960 px without waiting.
- Paced playback still started on one four-second segment at 1× and
  1.25× without stalls. The delayed final playlist played to 36.020 s.
  The buffered seek took 11 ms after waiting 8.94 s for conversion.
- A separate load test on `6f887c4` used a 144-second VP9 film and
  256 generated songs in one folder shared by two libraries. The 12
  pairs of scan requests overlapped by 94–156 ms. All 24 scans found
  257 files and no additions. The film kept its file ID, sought to
  92.5 s in 13 ms and presented 2,850 frames on one session without
  stalls or drops. Original hashes and cleanup passed.

## Cycle 293: finish the last mpv event request before closing the test page

On `c58cf82` the direct relay test proved that changing profiles
withdrew subtitle access. Its browser closed while Playwright
was replying to an mpv event request. The tests passed but Playwright
reported a `TargetClosedError`. Tracing the binding confirmed a late
reply to `nativeCommand` for `events`.

Polling every 4 ms reproduced the exception twice in three runs.
The test adapter now keeps the pending promise. The relay and embedded
subtitle checks stop the timer and await that promise before closing
a page that still has an active player. Six accelerated repeats, all
three relay delivery paths and the series tests passed with no late
reply or traceback. Both cleanup audits passed. This only changes tests.

The same full run showed the adaptive VP9 frame in 663 ms, down from
1,096 ms. Both 180-second native WebKit runs switched down and back
without stalls or seeks. The Apple TV player resumed at 4,025 ms after
its conversion was cleared. Neither the earlier Chromium music pause
nor the full minute at 4,000 ms in AVPlayer recurred. Their causes
remain uncertain.

## Cycle 294: integrated verification

The unskipped Phase 1–7 run on `9fe5fec` exited successfully in
2 h 19 min 18 s. All 49 Phase 7.5 scripts ran, with additional S3 runs
for car playback, channels and encoder selection. All 12 cleanup audits
passed. There were no Playwright callback exceptions or Python tracebacks.

- Both local Rust workspace runs passed 488 tests each. Identification,
  catalog timing and the external database upgrade ran separately and
  passed. Each of five TypeScript passes ran 602 tests. Clippy, generated
  API checks, builds, both PostgreSQL modes, restore, relay, real libmpv
  and VideoToolbox on local files and MinIO passed.
- The 364-file identification benchmark had no wrong, missing or
  unexpected Pending results in any category. Local TMDB fixtures gave
  364 correct. Keyless mode gave 360 correct and four incomplete movie years.
- On 21,200 items the Watch, Listen and Read home endpoints had p95 times
  of 45.9, 78.1 and 20.7 ms. Browser room clocks differed by at most 61 ms
  after reconnect and 8 ms after a 1.212 s encrypted input stall.
- Direct encrypted listening renewed at 280.5 s and read 5,571,920 bytes
  from MinIO. The worker and relay carried zero media bytes. Four pairs
  of competing remuxes and rescans peaked at 4.6 MiB of combined scratch
  and 280.9 MiB of sampled worker memory. Scratch emptied after each pair.
- Both 180-second WebKit runs switched 960 → 480 → 960 px without stalls
  or seeks. Rapid keyboard seeks landed at 22.332 s on track 2, paused
  at 1.25×. On macOS the Apple TV player resumed at 4,023 ms after its
  paused conversion expired. The relay subtitle checks passed on worker
  streams, HLS and direct S3 without a late event reply.

Each path played the same 36-second file during rescans, presented
397 frames and used one session with no drops or stalls. HLS seek times
exclude the 7–11 ms needed to confirm the target was buffered.

| Path | First frame (ms) | Seek (ms) | Sampled CPU (s) | Peak RSS (MiB) | Scratch (MiB) | Media bytes |
|---|---:|---:|---:|---:|---:|---:|
| Direct | 530 | 29 | 0.43 | 79.5 | 0 | 10,799,408 |
| Remux | 508 | 13 | 0.22 | 81.2 | 7.82 | 8,196,052 |
| Convert audio | 529 | 7 | 0.40 | 110.3 | 8.35 | 8,759,897 |
| Adaptive VP9 at 20.41× | 679 | 14 | 7.75 | 455.0 | 7.61 | 5,620,199 |

An earlier run on the same commit stopped in Phase 6. Five tests received
HTTP 500 when starting encrypted uploads. The reported status alone did
not identify the cause. All 18 launch and renewal tests passed unchanged
on four fresh MinIO instances and in the subsequent full run. No retries
were added. The earlier Chromium music pause and AVPlayer freeze also
remain unexplained.
