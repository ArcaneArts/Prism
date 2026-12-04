# Identification

How Prism decides what a file is, from the moment a scan finds it to the moment someone fixes it by
hand. Video, music and ebooks follow the same order: what the file says about itself, then its
name, then an online provider, then a person.

## 1. Tags and embedded metadata

Ingest reads what the file carries: ID3/Vorbis/MP4 tags for audio, the OPF for EPUB, and for PDF
the Info `Title`, then the XMP `dc:title`, then the heading of page 1 (the longest line in the
largest type), then the first outline entry. A tag that is present always wins; nothing later
overwrites it.

## 2. The file name

When tags leave gaps, the name fills them.

- **Video:** `prism_media::parser` reads titles, years, `SxxEyy` and release noise; an `.nfo` next
  to the file wins over the name.
- **Music:** `prism_media::audio_name` reads `Artist - Title`, featured artists (moved into the
  title as `(feat. ...)`), track numbers and `Artist/Album/NN Title` folders. It strips download
  damage (`.mp3.mp3`, `_1504125383286` timestamps, ` (1)` copy markers) and upload noise
  (`[Premiere]`, `(Official Video)`) but keeps versions (Remix, Edit, Live). Only when nothing
  parses does a track land under "Unknown Artist". Untagged singles in one folder form one
  "Various Artists" album. Parsed tracks stay eligible for AcoustID.
- **Ebooks:** machine names (ULIDs, UUIDs, hex digests, timestamps, `-export`, `scan_0001`) are
  never used as titles. With nothing better, the book is "Untitled PDF" or "Untitled EPUB" and
  waits in Pending.

## 3. Online match and confidence

With **Online matching for music and books** on (Admin > Settings, on by default), an `enrich_metadata`
job asks MusicBrainz about music with no artist tag, and Open Library about ebooks with no author or
cover. Video uses TMDB the same way. The verdict comes from `prism_media::metadata_match`:

| Verdict | Music (MusicBrainz) | Books (Open Library) |
| --- | --- | --- |
| Confident: applied | Title similarity >= 0.95, a shared artist, length within 5 s (when both are known), search score >= 90 | An ISBN hit, or title >= 0.95 by a shared author |
| Suggestion: item goes to Pending | Title >= 0.6 with a shared artist, or >= 0.8 when the artist is unknown; top 3 kept | Same thresholds against the author |
| No match | Anything else; nothing stored | Anything else |

Without a known artist or author a match is never applied, only suggested. A confident match adds
ids (`musicbrainz`, `musicbrainz_release`, `openlibrary`), a missing year, and a book's missing
author and cover. It never renames an item or moves a track to another album.

AcoustID fingerprinting and video keyframe hashing are opt-in and add suggestions the same way.

## 4. Pending

Import > Pending lists files that need a person: unmatched video, items with suggestions, and books
with no usable title. Each row shows what ingest made of the file (title and artist or author) and
its strongest suggestion as a one-click accept. Identify opens the full search, prefilled from the
parsed title and artist or author, never the raw file name. Accepting marks the item `manual`.

## 5. Re-identify

Admin > Libraries > Re-identify runs steps 1 to 3 again over a library with today's logic. It
touches items identified automatically, not at all, or needing review. It never touches `manual`
or `metadata_locked` items. Old suggestions are cleared and albums left empty are removed (curated
ones stay). It runs as a `reidentify_library` job with progress.

## Cloud-only files

A synced folder (iCloud Drive and similar) can hold placeholders whose contents are not on disk.

- The main job queue never downloads. A cloud-only file is identified from its name right away.
- Work that needs the contents (tags, probing, fingerprints) goes to the cloud lane, which
  downloads one file at a time, does every queued job for it, then removes the download.
- Each source has a **Download cloud files** switch (Admin > Storage, on by default). Off, the
  cloud lane skips that source and its cloud-only files keep their name-based identification.
- Online lookups and re-identify read only the database and the file name, so they never download.

## Provider etiquette

- Every MusicBrainz and Open Library request waits for a process-wide slot: at most one per 1.1 s
  per service (`prism_media::polite`). A 503 or 429 backs off (Retry-After, else 2, 4, 8 s) and
  retries.
- Online jobs run in their own lane, so pacing never holds up scanning.
- The User-Agent is the generic `PrismMediaServer/<version> (https://github.com/ArcaneArts/Prism)`.
  It never carries the user's name, email, server name or library details.
- Tests point every provider at local mock servers (`PRISM_*_API_BASE_URL`); worker tests that
  don't need a provider point it at a dead port.
