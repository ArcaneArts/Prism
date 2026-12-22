# Architecture notes

## Background jobs

Jobs live in the `jobs` table and run in three lanes (`worker_loop.rs`):

- **Main:** one loop per CPU core (`prism_core::background_job_workers()`), so a 16-core machine
  runs 16 jobs at once. Scans, probes, identification, loudness, fingerprints and markers run here.
- **Cloud:** one loop that downloads one cloud-only file at a time.
- **Online:** one loop paced for MusicBrainz and Open Library.

`job_gate.rs` keeps parallel jobs from stepping on each other:

- Two jobs for the same file never run at once.
- `reidentify_library` waits for running jobs and runs alone.
- Finding or creating a shared parent (album, series, season, folder audiobook) takes a
  PostgreSQL advisory lock on its key (`CreateLock`), so it is created once.

Most failed jobs run again after 30 s, 2 min and 8 min (`run_after`); the fourth failure is final.
`scan_source` and `probe_object` use those retries. A successful retry clears the job error.
`reidentify_library` processes readable files, then reports failed listings and file reads
once without rerunning the whole library. It preserves previous matches and review suggestions
until it can read the file and skips empty-album cleanup on an incomplete run.
Scan and Rescan all queue unfinished work again (see `docs/IDENTIFICATION.md`).

The connection pool is sized to match: two connections per main loop plus 16 for the API, at most
80. The embedded PostgreSQL allows 100.

## Live players

Opening media does not advertise a player. The local player reports state and absolute
position on change and every five seconds to `PUT /api/v1/playback/session/{session_id}/player`.
Only the sign-in family that opened playback can report. The worker keeps the highest
sequence per opening, including withdrawals, so an older report cannot undo a stop.
Reports expire after 30 seconds of silence. Profile switches retire that sign-in's old
players. Watch Together, Cast and AirPlay have separate controls and do not report here.

`GET /api/v1/playback/players` checks both sign-ins, the active profile, current library
access, tab, rating and file attachment. The worker supplies device and catalog labels.
The list exposes an independent player ID, never a playback URL, session ID or key. Two
devices playing the same title stay distinct, even when the admin dashboard groups them.
This state lives in memory and does not replace saved progress or launch resume.

Players that can take commands include their transport in reports. Another sign-in can
`POST /api/v1/playback/players/{player_id}/command` with the revision and worker timestamp
from a list fetched in the last ten seconds. The worker accepts one command per revision,
checks queue direction or seek bounds and returns 202, not a playback confirmation.
An empty `player_command_pending` event wakes the profile's players. A missed event
costs at most the next heartbeat on an active connection.

Paused Listen queues can move to another live client without exposing a playback URL or
session credential. `GET /api/v1/playback/players/{player_id}/move` returns a short-lived,
revisioned offer containing the current file, absolute position, queue item IDs, ordering
settings, repeat mode, rate and silence-skip state. The destination stages that queue and
reports a paused player with the same revision; only then does
`POST /api/v1/playback/players/{player_id}/move` authorize the destination session and
send a `release` command to the source. The source stops only after it reports the release,
and the destination begins from the offered file and position. A denied or unavailable
destination leaves the source paused. The move is deliberately limited to paused Listen
players with a queue and an empty destination queue; a normal Next action starts the next
track at zero rather than carrying the previous track's position.

Before returning a command on a report, the worker rechecks both sign-ins, the file,
profile, access and live transport. The same revision can return again until acknowledged
or eight seconds elapse. The player ignores duplicate, stale and late replies, applies
the action to the current engine and acknowledges on its next report. The picker shows
the reported clock, never a position inferred from a button press. Clients without
transport support stay visible without controls.

## Large files

New and rewritten Rust files stay under about 600 lines; a module that grows past that becomes a
folder (`ingest/`, `identifier/`, `fingerprinting/`). A few existing files are still larger. Each
was already over or at the limit before the identification work, which changed only a few lines
in them; splitting them belongs to the planned crate extraction and handler cleanup (Cycles 10 and
11), not to a feature change.

| File | Lines | Why it is still one file |
| --- | --- | --- |
| `crates/prism-worker-lib/src/routes/catalog.rs` | 1132 | Item, album, series and home handlers that share row-to-DTO helpers. It shrank from 1161 when Pending moved to `routes/pending.rs`; the rest moves out with the handler cleanup. |
| `crates/prism-db/src/repos/catalog.rs` | 962 | The catalog queries in one place; a split by table waits for the crate extraction. |
| `crates/prism-protocol/src/dto.rs` | 664 | API types in one module so the OpenAPI schema list stays in one place. Gained a few optional fields (additive). |
| `crates/prism-worker-lib/src/routes/admin.rs` | 635 | Admin handlers (settings, sources, connections, libraries, users). Gained one line (the source DTO field); the new source-switch and re-identify routes went to `routes/identification.rs` instead. |
| `crates/prism-protocol/src/phase3.rs` | 608 | Phase 3 API types; crossed 600 with the feature-settings field and the re-identify job type. |

Integration tests under `crates/prism-worker-lib/tests/` are long by nature (each file is one
end-to-end scenario with its fixtures) and are not held to the limit.
