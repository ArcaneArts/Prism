# Identification

How Prism decides what a file is, from the moment a scan finds it to the moment someone fixes it by
hand. Video, music and ebooks follow the same order: what the file says about itself, then its
name, then an online provider, then a person.

## 1. Tags and embedded metadata

Ingest reads what the file carries: ID3/Vorbis/MP4 tags and embedded cover art for audio, the OPF
for EPUB, and for PDF the Info `Title`, then the XMP `dc:title`, then the heading of page 1 (the
longest line in the largest type), then the first outline entry. A tag that is present wins over
the file name. Placeholder values count as missing: a link in a tag (web rips put
`youtube.com/watch?v=…` in the album) and the `0` rippers write for an unknown year, track or disc.

## 2. The file name

When tags leave gaps, the name fills them.

- **Video:** `prism_media::parser` reads the title, year, season and episode, and strips release
  noise. An `.nfo` next to the file wins over the name: its TMDB id is used as it is, and without
  one its title names the search.
  - **Episodes.** `S01E01` and `1x01`; multi-episode files (`S01E01-E02`, `S02E12E13`, and
    `S01E01-E03` for three), which get one item per episode on the same file; anime release names
    (`[Group] Show - 12 [1080p][ABCD1234]`: the group, checksum and release details go, and a
    number with no season is an absolute episode); daily shows (`Show.2024.03.14`, an air date);
    bare numbers inside a season folder (`05 - Title`, `Episode 6`, `101`, `[4.13]`, `S4.E15`);
    and specials (`S00E01`, or a numbered file in `Specials/`).
  - **The show's name** comes from the nearest folder that isn't a season, specials or extras
    folder, or a grouping such as `TV`, `Downloads` or `Anime`. Inside `Show/Season N/` the folder
    leads and the file's name is the fallback, so `GoT.S08E04` is Game of Thrones. Elsewhere the
    file's name leads.
  - **Films.** The year is the last one after a title (`Blade.Runner.2049.2017`, `1917.2019`).
    Stacked parts (`- cd1`, `- pt2`) are parts of one film. A `Title (Year)` folder names the film,
    and a file name that says nothing (`movie`, `VIDEO_TS`, `title_t00`) uses the folder alone.
    A filename with the same year can lead if it adds at least two words to a multiword
    folder title. It must start with that title or spell out a leading acronym and end
    with the rest of the folder title. Prism keeps the folder as a fallback. Stacked files
    and names with episode, part, disc or edition labels keep the folder title first.
    `{tmdb-…}`, `[imdbid-tt…]` and `[tvdbid-…]` tags give the id. When the name and folder leave
    the year blank, an explicit `year`, `release_year`, `release_date`, or equivalent
    original-release tag in the container or picture stream can supply it. Creation timestamps
    are not treated as release years, and runtime or title alone never invents one.
  - **Extras** are read from extras folders (`Featurettes/`, `Behind The Scenes/`, …), suffixes
    (`-trailer`, `-featurette`, `-commentary`) and anime tags (`NCOP`, `NCED`); see "Extras and
    missing episodes" below. Release samples leave Pending after identification. Files in
    personal folders (`Home Videos`, `DCIM`, `Screen Recordings`) and recordings
    (`Zoom Meeting 2021-03-04`) wait in Pending.
  - **Titles compare** with accents folded, apostrophes dropped, `&` read as `and`, and sequel
    numerals alike (`II` = `2`), so "Pans Labyrinth", "Amelie" and "Rocky 2" match.
- **Audiobooks:** `prism_media::parse_audiobook_path` reads `Author/Title/` and
  `Author/Series/Title/` folders (skipping generic ones such as `Audiobooks` and `CD 1`), and in a
  name `Author - Title`, `Title by Author`, `Series N - Title`, `Book N - Title`, `YYYY - Title`,
  `[B0…]` (an ASIN) and `(Narrated by X)` or `{X}`. When both sides of `X - Y` look like a person's
  name, the order is a guess and the online lookup tries it both ways. Tags still win.
- **Podcasts:** the show is the album tag, else the nearest folder that isn't generic or a season
  (`prism_media::parse_podcast_path`). Episode titles lose the show's name or initials, dates (kept
  as the published date) and `S01 Episode 01`, `#400` and `Ep` prefixes, which become the episode
  and season numbers. A video selected without its folder can still go to Watch as a podcast.
  Prism reads the container's podcast flag or a complete Podcast, Podcasts or Video Podcast
  genre. The album and title name the show and episode. Links and placeholders are ignored.
  A file name can supply missing episode numbers, season or date.
- **Music:** `prism_media::audio_name` reads `Artist - Title`, featured artists (moved into the
  title as `(feat. ...)`), track numbers and `Artist/Album/NN Title` folders. It strips download
  damage (`.mp3.mp3`, `_1504125383286` timestamps, ` (1)` copy markers) and upload noise
  (`[Premiere]`, `(Official Video)`) but keeps versions (Remix, Edit, Live). Generic recording
  names such as `Track 07`, `Recording 12`, `New Recording 3`, `Voice 001`, timestamp-style names
  and hash-like names are not treated as titles. Placeholder tags such as `Unknown Artist`,
  `Unknown Album` and generic track titles are dropped. A real embedded title can stand alone.
  A generic name or a filename-only title without an artist stays `unclassified_audio` in
  Pending. Online matching can suggest recordings for a descriptive title, but the worker
  does not search music catalogs for generic recording names.
- **Music albums:** an album tag names the album. Without one, an `Artist/Album/` layout or a
  folder of numbered tracks (`01 Title`) is an album. Anything else, like a download folder of
  songs by different artists, is not: each track is its own single by its artist, as streaming
  services show singles, until online matching finds the release it came from. Disc and part folders
  such as `CD1`, `CD2` and `Disc 2` are ignored when deriving an artist or album, and compound
  track numbers such as `1-01` are parsed without becoming part of the title. A filename-derived
  single or album can be replaced by online matching when the embedded tags omitted the album;
  fully tagged albums remain authoritative.
- **Ebooks:** Prism ignores machine names (ULIDs, UUIDs, hex digests, timestamps, `-export`,
  `scan_0001`), scanner dates like `Scan 2025-02-18 13.15.09.pdf` and generic file names like
  `book.epub` or `ebook (2).epub`. **Import All** lets you identify these yourself or choose
  **Upload anyway**. The scanner still reads the file: an embedded title like *Book* or a PDF
  heading wins. Without a title, the book opens in Read as *Untitled PDF* or *Untitled EPUB*
  and stays in Pending unless you identify it or Prism confirms an ISBN.
  For a file named only by ISBN, choose **Upload anyway** to let the worker read the book
  before looking up the number. An embedded title takes priority over the file name.
  If the book and its Calibre `metadata.opf` leave gaps, Prism reads credits such as
  `An Island by Robin Lake`, `An Island (Robin Lake)` or `Lake, Robin - An Island`.
  It accepts either order around ` - ` when only one fits. When both orders are plausible,
  Import All and the background matcher query both title/author orders and apply the credit
  only when one complete response identifies the same exact work. Conflicting or incomplete
  results stay in Pending as suggestions. If the file already gives a different title or
  author, Prism doesn't mix that credit with the file name. Slugged names with a trailing
  two-part credit such as `the-three-body-problem-cixin-liu.epub` become *The Three Body
  Problem* by Cixin Liu. Structural series-volume prefixes such as `Discworld 01 -` are removed
  from the displayed title. For a parenthetical multi-author credit, Prism uses only the lead
  author when the embedded title agrees with the filename; it does not invent a full author
  list from an otherwise ambiguous parenthesis. Copy markers such as `(1)` stay in the
  displayed title, although they are ignored when recognizing generic copied filenames. It
  ignores `Unknown` fields, `Unknown Author` credits and export stamps like
  `Microsoft Word - RPT_final.docx`.
- **Comics:** `ComicInfo.xml` takes precedence. Missing series and issue numbers come from the
  original file name, even on encrypted storage. `Starfall Rangers 002 (of 12) (2022).cbr`
  becomes `Starfall Rangers #2`. Prism recognizes `#12.5`, `v02`, `Vol. 2` and trailing release
  labels such as `(Digital)`. A year alone doesn't become an issue. If an earlier scan used a
  temporary `prism-analysis-…` name, use **Rescan all** to update automatic matches.

## 3. Online match and confidence

With **Online matching for music and books** on (Admin > Settings, on by default), an `enrich_metadata`
job looks up music missing an artist tag, an album or a cover, titled ebooks missing an author
or cover, and untitled ebooks with a valid ISBN.
Music asks three catalogs in turn and stops at the first confident match: **Deezer**, then
**iTunes**, then **MusicBrainz** (Deezer and iTunes need no key and cover most electronic and
independent releases; MusicBrainz is the open fallback). Books ask Open Library. The verdict comes
from `prism_media::metadata_match`:

| Verdict | Music | Books (Open Library) |
| --- | --- | --- |
| Confident: applied | Title similarity >= 0.95 (`(Original Mix)`-style labels ignored, remixes not), a shared artist, length within 5 s (when both are known); MusicBrainz also needs search score >= 90 | A confirmed ISBN, title >= 0.95 by a shared author, or a complete title search whose exact-title works all corroborate one author |
| Suggestion: item goes to Pending | Title >= 0.6 with a shared artist, or >= 0.8 when the artist is unknown; top 3 kept | Same thresholds against the author |
| No match | Anything else; nothing stored | Anything else |

During a background scan, a music catalog search without a known artist can only suggest a match.
For a book without a known author, the complete result set must have exact-title works that all
corroborate one author. Incomplete, authorless or conflicting results can only suggest a match.
When one recording is on several releases, the artist's
own single or album beats a compilation that repeats it.

**Import All** checks the name before upload. For EPUB and PDF it requires one exact title
after normalization and, when the name gives an author, the same author. For an ambiguous
`Title - Author` name it tries both orders and requires one corroborated exact work.
Conflicting or truncated results wait for your choice. The upload keeps the selected author. Choose
**Upload anyway** to use the file's own metadata instead. Comics take this route so Prism
can read the archive. Turning off online matching stops automatic pre-upload searches for
music and books. You can still search manually.

Prism checks the ISBN-10 or ISBN-13 check digit before asking Open Library for the number
alone. Exactly one work must list that ISBN and have a useful title. Missing, conflicting or
truncated results leave the book as it was. A confirmed match can name an untitled book and
fill missing details without replacing a local title, cover or manual choice. If you turn
online matching back on, use **Rescan all** to retry earlier imports.

A confident music match is applied in full: the track takes the catalog's title and artist, moves
onto the release's album (created on first sight, credited to the main artists without featured
ones) and both get the release's cover, which replaces a web rip's embedded video frame. The
single it leaves is removed once empty. A track whose tags name it keeps its title, artist and
album and only gains what is missing. Ids are stored per catalog (`deezer`, `itunes`,
`musicbrainz`, each with a `_release`). When no cover is found, the artist's picture from Deezer
stands in on the track and its single. A book gains its missing author and cover.

Audiobooks, podcasts and lyrics are looked up on the same lane, with no keys:

- **Audiobooks.** A book with an ASIN in its name (`[B0…]`) goes straight to Audnexus. Otherwise
  Audible's catalog search finds it by title and author, and Open Library is the fallback. The
  title must be >= 0.95 similar, by a shared author. The book gains its author, series and summary;
  its narrator, ASIN, publisher, release year, cover and chapters only when the edition is certain
  (one edition within 3% or 5 minutes of the book's length, or every match read by the same
  narrators). A book with no match keeps what its tags and path gave it and never goes to Pending.
- **Podcasts.** iTunes podcast search for the show's name (the tag album, else the folder). An exact
  name, or the only show holding every word of a longer name, sets the show's directory name and
  artwork. Answers are cached for 30 days (`provider_lookups`), so a show costs one search.
- **Lyrics.** A track with no `.lrc` and no embedded lyrics asks LRCLIB once it has an artist
  (`fetch_lyrics`, claimed after matching). A miss is asked again after 30 days. Lyrics in the file
  always win.

AcoustID fingerprinting (requires an API key) and video keyframe hashing are opt-in. Before
an AcoustID lookup, the worker checks the file again, including during backfill and individual
admin requests. A usable title, artist or album-artist tag rules out the lookup. Accepting a
music suggestion in Pending keeps the item ID and applies the match, album and cover included.

### Music: the vote across sources

AcoustID links some prints to the wrong recording, so a fingerprint hit is never taken on its own
word. Whenever either job adds music suggestions, `fingerprinting::vote` weighs every answer for
the file (`prism_media::metadata_match::tally_opinions`):

- Two answers name the same recording when their titles are >= 0.85 alike, their artists are
  related (shared, or one side's artist in the other's title) and their lengths are within 10 s.
- Each other source naming the same recording halves the remaining doubt in an answer. The file's
  own words (tags or name) vote on fingerprint answers only, since catalog answers were found by
  searching those words.
- A fingerprint answer whose artist and title both differ from the file's, or whose length is
  more than 10 s off, keeps 30 % of its score when no catalog backs it. One the file neither
  backs nor contradicts keeps 75 %.
- When the fingerprint and a catalog agree (>= 0.9 after the vote) and the file does not say
  otherwise, Prism can apply the catalog entry automatically to a track. For unclassified
  audio the vote ranks suggestions, but you choose whether to turn the recording into a track.

Each suggestion's evidence names the sources that agree ("The AcoustID fingerprint + Deezer + the
file name agree") or says the fingerprint stands alone and what the file says instead.

### Video: searching, episodes and ties

- Films and shows are searched on TMDB when a key is set, and shows on TVmaze without one. Each of
  the name's title queries (the file's or folder's name, then the other one, then their other
  numeral spellings; at most four) is searched until one gives a confident match. When none does,
  the top results' other names (TMDB alternative titles, TVmaze AKAs) are compared too, so
  `Sousou no Frieren` finds "Frieren: Beyond Journey's End". A film needs a year for that.
- IMDb and TVDB ids go through TMDB's `/find`, or TVmaze's lookup without a key.
- Absolute episode numbers are counted through the show's regular seasons (TMDB's seasons, or
  TVmaze's episode list without a key). Air dates are looked up in TMDB's season lists, or TVmaze's
  episodes by date, and two episodes on one date leave the file in Pending. A `{tmdb-…}` show
  folder on a worker with no key files numbered episodes, but an absolute number or a date there
  waits in Pending.
- Ties between same-named titles:
  - A country tag in a show's name (`The Office (UK)`, `[US]`, a trailing `US`) keeps only shows
    from that country.
  - When only one of the shows has the file's season and episode, that one is chosen.
  - A feature-length film with no year is matched by running time when exactly one same-titled
    film is within 6% or 4 minutes of it.
  - Otherwise the file waits in Pending.
- Video on S3 is probed at identification, so its running time is known: from a temporary sparse
  copy holding the first and last 16 MiB (files up to 32 MiB are copied whole), decrypted when the
  source is encrypted and deleted right after ffprobe. For S3, Prism computes the OpenSubtitles
  hash and content fingerprint from the size and first and last 64 KiB of the same plaintext
  copy. It never samples the sparse middle. For audio and books it uses the whole temporary
  copy for tags and the same edge samples for hashes.

### Movie versions

Within a library, the first automatic match for a provider's movie ID keeps its
primary file. Other automatically matched cuts join it as versions. Concurrent
scans carry over their subtitles, extras and collection memberships. A version
can supply missing cover art. Manual matches and locked titles stay separate.

### Extras and missing episodes

- An extra is attached to its film or show (`item_kind = 'extra'` with `parent_id`) and listed in
  the title's Extras row. Its label comes from its anime tag (`NCOP1` is "Creditless opening 1"),
  then its suffix (`-trailer`), then its extras folder, then a phrase in its name, else "Extra".
- The parent is the one matched film or show with a file in the extra's title folder (the path
  without its trailing extras and season folders). A folder holding two titles, or none yet,
  leaves the extra in Pending, and it is attached when a title there is matched, by a scan or by
  hand. Samples are never attached.
- Prism recognizes a `Sample` folder, a `-sample` or `.sample` suffix, and names such as
  `sample.mkv` or `sample-02.mp4`. A year in `Sample (2010).mkv` isn't a sample number.
  Each library remembers the exclusion for that file version. Another scan won't recreate
  the Pending item or queue another probe. Replacing the file, attaching a new library or
  adding a local `.nfo` with a TMDB ID triggers identification again. A title alone in the
  sidecar doesn't override the exclusion. Manual matches, locked items and original files stay intact.
- Extras take their parent's rating, so Kids limits apply, and stay out of search and child lists.
- Missing episodes: each provider season's episode list is cached for a week
  (`provider_season_episodes`). `GET /api/v1/items/{id}/missing-episodes` (a show or a season)
  lists the aired episodes, in seasons the library holds, that it doesn't have.

### Video without a TMDB key

TMDB is used whenever a key is set. Without one, episodes are looked up on **TVmaze** (no key)
with the same confidence rules, which brings the show's poster and backdrop and each episode's
title, summary and still. A movie is filed as a movie under its parsed title and year (`avatar.mp4`
becomes "Avatar") so it never shows as a file name, unless it is in an extras folder
(`Featurettes/`, `Behind the Scenes/`, ...), next to a show's episodes, or shorter than 40 minutes
with no year. Explicit release-year tags from the local media probe are also honored without a
provider; creation timestamps are ignored. It has no poster until a TMDB key is set and the
library is rescanned (Rescan all).

## 4. Pending

A newly discovered file can appear here while the worker reads it. Listen may already
show its title when the source is still processing. The worker sends an
`item_processing_updated` event after saving the final state so open clients
can refresh Pending even if they already refreshed when the title arrived.

Settings > Import (Pending) lists files that need a person: unmatched video, items with suggestions, and books
with no usable title. Each row shows what ingest made of the file (title and artist or author) and
its strongest suggestion as a one-click accept. Identify opens the full search, prefilled from the
parsed title and artist or author, never the raw file name. Accepting marks the item `manual`.

Files that belong together are listed as a group: a show's episodes by the show's name, and songs
by album tag and artist, or else by folder. A group can accept all its suggestions at once, and a
show's group can be identified as one show ("Identify show"): each episode is filed with the
season and episode its name gives. "Accept N confident" accepts every suggestion at least 80% sure.
A bulk action reports the files it couldn't identify and still files the rest.

## 4a. Fixing a title

Every detail page has Edit details and Fix match (in the `…` menu; for books, on the card), for
the main profile:

- **Edit details** changes the title, year, summary and the kind's own fields (author, narrator,
  series, artist, show, numbers), and the poster or backdrop: one the matched catalogs offer, or
  an upload. Saving locks the item (`metadata_locked`) unless the lock is switched off, so Rescan
  all and online matching leave it alone.
- **Fix match** searches the catalog again. A show is re-filed whole: every episode moves to the
  picked show with its season and episode, and so do its extras. A podcast is renamed for all its
  episodes, to the directory's show or to the name typed. Without a TMDB key, shows are searched
  on TVmaze.

## 5. Scanning, rescanning and removing

A library's page (Admin > Libraries, then the library) holds the controls, for the library and for
each storage location it files from:

- **Scan** lists a source's files and probes new and changed ones. It also queues again any file
  whose processing never finished (it failed, or the worker stopped mid-way).
  When you attach an indexed source to another library, its files appear there by name
  while Prism identifies them. If that scan stops, choose **Scan** again to finish the
  new library's entries. You don't need to remove the source or run **Rescan all**.
  If you replace a file at the same path and the scan fails, retry **Scan** on each
  affected location. Prism keeps the item and its edits. Replacing the file again
  while its probe waits in the queue makes that job read the latest version.
  A successful video probe replaces the stream details, including audio tracks and HDR
  labels that no longer apply. The primary file supplies the movie's runtime and seek
  previews. Playing a different cut uses that cut's own probed runtime.
  A library scan tries the other locations if it can't list a folder or bucket. The failed
  location shows as **offline** with its last successful scan time unchanged. Reconnect the
  drive or restore access to the bucket, then choose **Scan** on that row to clear the error.
  A successful listing leaves the location online even if a file can't be read. A new file
  stays in Pending while its background job retries. A successful retry keeps its item ID.
- **Rescan all** (a library) scans its sources, then runs steps 1 to 3 again with today's logic
  for files it found whose items were identified automatically, failed, were never identified,
  or need review. Files it didn't find keep their catalog entries and suggestions, even when
  an unmounted drive leaves an empty folder. If a listed file can't be read or decrypted,
  Prism keeps its previous match, hashes and suggestions and continues with the other files.
  Online lookups and AcoustID fingerprinting are
  queued again, so Prism retries work that failed during an outage or with a wrong API key.
  A show's extra that an older run filed as a movie
  goes back to an unidentified video. It never touches `manual` or `metadata_locked` items. Old
  suggestions are cleared on reidentification. A complete run removes empty albums except
  those you curated. It runs as a
  `reidentify_library` job with progress.
- **Remove** (a source) drops its indexed files and the items that played only those files, with
  albums, seasons and shows left empty. An encrypted S3 source needs explicit confirmation: Prism
  holds the only keys to its files. **Remove** (a library) drops everything filed in it; its
  sources stay. Neither touches the files themselves.

Most failed background jobs run again after 30 s, 2 min and 8 min before Prism marks them
failed. An incomplete **Rescan all** reports listing or file read failures once. Restore
access and run **Rescan all** again to redo identification for previously matched files.

**Files that aren't media.** A scan or upload names each file's kind from its name
(`DetectedKind::from_file_name`). System files (`.DS_Store` and other dot files, `Thumbs.db`,
`desktop.ini`), unfinished downloads (`.part`, `.!qB`, `.crdownload`), and sidecars, playlists,
documents, checksums and archives (`.cue`, `.log`, `.m3u`, `.txt`, `.xml`, `.db`,
`.md5`, `.torrent`, `.zip`, …) are `other`: they are listed with the storage's files but never
probed, filed or shown in Pending. Before, they sat in Pending as unknown files. A rescan updates
files an older scan called unknown.

## Cloud-only files

A synced folder (iCloud Drive and similar) can hold placeholders whose contents are not on disk.

- The main job queue never downloads. A cloud-only file is identified from its name right away.
- Work that needs the contents (tags, probing, fingerprints) goes to the cloud lane, which
  downloads one file at a time, does every queued job for it, then removes the download.
- Each source has a **Download cloud files** switch (on the library's page, under Storage; on by default). Off, the
  cloud lane skips that source and its cloud-only files keep their name-based identification.
- Online lookups and Rescan all read only the database and the file name, so they never download.
- Video scrub thumbnails (trickplay) are made after a file is identified, so a long video gets its
  name right away.

## Benchmark

Every identification change is scored before it lands. `tests/fixtures/identification/` holds 364
real-world paths across every kind with the answer each should get, and
`crates/prism-worker-lib/tests/identification_bench_test.rs` (ignored by default) writes them as
real files, serves every catalog from one local mock, scans them with a real worker and grades each
file correct, incomplete, pending, wrong or missing, once with a TMDB key and once without. It
checks wrong answers and missing files separately against `baseline.json` for each kind
and mode. Either count increasing fails the run.

```
cargo test -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture
```

`PRISM_BENCH_REPORT=<file>` also writes the tables as Markdown. The fixtures'
[README](../tests/fixtures/identification/README.md) explains the rest, and
[`PHASE_6.md`](./PHASE_6.md) records each cycle's numbers.

### Cycle 97 evidence

The focused music regressions passed:

```text
cargo test -p prism-media audio_name::tests --lib
cargo test -p prism-media placeholder_tag_tests --lib
cargo test -p prism-worker-lib ingest::audio::tests --lib
```

The full benchmark passed with 358 correct / 0 incomplete / 4 Pending / 2 wrong / 0 missing
with TMDB and 352 / 4 / 4 / 4 / 0 keyless. All 54 music tracks were correct in both modes.
The remaining failures are three ebook filename normalization cases, one ambiguous ebook Pending
case, three expected ignored sample files still in Pending, four keyless movie rows missing years
and two keyless movie title mismatches.

### Cycle 98 evidence

The ebook filename regressions passed:

```text
cargo test -p prism-media ebook::name::tests --lib
```

The full benchmark passed twice after the change:

```text
cargo test -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture
```

Counts are correct / incomplete / Pending / wrong / missing. Ebook results are 24 / 0 / 1 / 0 / 0
in both modes, and the complete catalog results are 360 / 0 / 4 / 0 / 0 with TMDB and
354 / 4 / 4 / 2 / 0 keyless. Music remains 54 / 0 / 0 / 0 / 0 in both modes. The one ebook
Pending row is the intentionally ambiguous `Discworld 01` case; the other remaining rows are
expected ignored sample video files and keyless movie year/title gaps.

### Cycle 99 evidence

The parser regressions passed:

```text
cargo test -p prism-media parser::tests --lib
```

The full benchmark passed in both modes. Keyless movie results improved from 78 correct / 4
incomplete / 2 wrong to 80 correct / 4 incomplete / 0 wrong, while TMDB remained at 84 correct /
0 incomplete / 0 Pending / 0 wrong. The complete catalog finished at 360 / 0 / 4 / 0 / 0 with
TMDB and 356 / 4 / 4 / 0 / 0 keyless. The corrected rows are the abbreviated `LOTR Two Towers`
and `Terminator 2` folder cases. The updated baseline allows zero wrong answers in every kind
and mode. The benchmark still counts incomplete, Pending and missing files separately.

### Cycle 118 evidence

The matcher regressions passed:

```text
cargo test --locked -p prism-media metadata_match::tests --lib
```

The full benchmark passed in both modes:

```text
cargo test --locked -p prism-worker-lib --test identification_bench_test -- --ignored --nocapture
```

TMDB finished at 364 correct / 0 incomplete / 0 Pending / 0 wrong / 0 missing. Keyless finished
at 360 correct / 4 incomplete / 0 Pending / 0 wrong / 0 missing. The four keyless movie rows have
the expected missing-year metadata; no ebook row remains Pending and no wrong count increased.

### Cycle 119 evidence

Video identification now recovers a year from explicit local release metadata when the parsed name
does not provide one. The extractor accepts case-insensitive `year`, `release_year`,
`release_date`, and original-release variants from the container or the first picture stream. It
rejects `creation_time`, arbitrary dates and values outside the supported four-digit range, so
runtime, title and file timestamps still cannot fabricate a release year. This applies before
NFO, explicit-id and keyless name filing while preserving existing NFO values.

The focused regressions passed:

```text
cargo test -p prism-media probe::tests::embedded_release_year_uses_explicit_release_tags_only --lib
cargo test -p prism-worker-lib --lib identifier::video::tests -- --nocapture
cargo clippy -p prism-media -p prism-worker-lib --all-targets -- -D warnings
```

The full ignored identification benchmark passed in both modes with no baseline change:
TMDB finished at 364 correct / 0 incomplete / 0 Pending / 0 wrong / 0 missing, and keyless at
360 correct / 4 incomplete / 0 Pending / 0 wrong / 0 missing across 364 fixtures. The four
keyless movie rows (`Moon`, `Primer`, `Ratatouille`, and `The Departed`) contain neither a year
in their path/name nor explicit release metadata, so they remain incomplete rather than being
guessed from a provider-free heuristic. `group_collections` was still queued when the benchmark
scored results.

## Provider etiquette

- Every catalog request waits for a process-wide slot per service (`prism_media::polite`): one per
  1.1 s for MusicBrainz, Open Library, Audible, Audnexus and LRCLIB, 3.1 s for iTunes (about 20 a minute), 0.55 s for TVmaze
  and 0.25 s for Deezer. A 503 or 429 backs off (Retry-After, else 2, 4, 8 s) and retries. A
  catalog that cannot be reached is skipped for five minutes. TVmaze answers are cached in memory,
  since every episode of a show asks for the same show.
- Online jobs run in their own lane, so pacing never holds up scanning.
- The User-Agent is the generic `PrismMediaServer/<version> (https://github.com/ArcaneArts/Prism)`.
  It never carries the user's name, email, server name or library details.
- Tests point every provider at local mock servers (`PRISM_*_API_BASE_URL`, including
  `PRISM_DEEZER_API_BASE_URL`, `PRISM_ITUNES_API_BASE_URL`, `PRISM_TVMAZE_API_BASE_URL`,
  `PRISM_AUDIBLE_API_BASE_URL`, `PRISM_AUDNEXUS_API_BASE_URL` and `PRISM_LRCLIB_API_BASE_URL`); worker
  tests that don't need a provider point it at a dead port.
