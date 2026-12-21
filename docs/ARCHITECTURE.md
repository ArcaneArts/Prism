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
