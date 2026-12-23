# Identification benchmark fixtures

The Phase 6 identification benchmark scores how Prism files a realistic library. Every
identification change comes with its numbers ([PHASE_6.md §1](../../../docs/PHASE_6.md)).

```sh
cargo test -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture
```

- `corpus.txt`: 364 files, one per line, with what each should become: a movie, an episode
  (multi-episode files list every episode), a track, an audiobook, a podcast episode, an ebook or
  comic, an extra or subtitle of a title, Pending (needs a person) or ignored (not media). The
  header of the file explains the columns and options (tags, EPUB/PDF/ComicInfo metadata, raw
  text, durations, groups of parts and versions).
- `catalog.json`: what the mocked providers know: TMDB and TVmaze (movies and shows, with decoys
  such as remakes, same-name shows told apart by their `country`, and junk-titled films), Deezer
  (tracks, with remixes, covers and compilation copies), Open Library, Audnexus, iTunes podcasts
  and LRCLIB. No real provider is contacted.
- `baseline.json` records counts by kind and mode. An increase in wrong answers or missing files
  fails the benchmark. A count absent from the baseline means zero.

The test writes every file (tiny real H.264 videos of the right length, silent tagged audio,
EPUBs, PDFs, comics and sidecars) into a temp folder, scans it with a real worker against the mock
catalogs and grades each file: correct, incomplete (right thing, missing a field), pending, wrong
(filed as something else, or junk filed at all) or missing. It runs twice, with a TMDB key and
keyless.

| Variable | Effect |
|---|---|
| `PRISM_BENCH_MODES=tmdb,keyless` | modes to run |
| `PRISM_BENCH_ONLY=<text>` | only fixtures whose path contains the text; skips the baseline check |
| `PRISM_BENCH_REPORT=<file.md>` | also write the tables and every non-correct file as Markdown |
| `PRISM_BENCH_WRITE_BASELINE=1` | store this run's counts as the new baseline |

Adding a case: add the line to `corpus.txt`, and anything a provider should find to
`catalog.json`, then run the benchmark. If the new case is answered wrongly today, the wrong count
rises; record it with `PRISM_BENCH_WRITE_BASELINE=1` in the same commit and say so in the cycle's
notes.
