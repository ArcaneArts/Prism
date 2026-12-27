# Running a Prism server: activity, collections, users and the dashboard

What a server owner sees and controls beyond the libraries themselves: the live import queue,
collections shared across libraries, people and their devices, and the admin dashboard. UI rules
for these screens are in [`UI.md`](./UI.md); this file covers how each one works and why.

On desktop, **Start at Login** launches Prism in the tray. Closing the
window hides it. Other devices can keep streaming, and scans and uploads
continue. **Restart Worker** ends active streams and starts the same worker
again. Start playback again to get a fresh stream. **Quit Prism** stops
the worker and its managed PostgreSQL process.

If the worker reports **failed to bind**, check the address and port.
Leave the existing server running if it still serves other viewers.
For a second worker, choose its own data directory and a free address
with `--bind` or `PRISM_BIND_ADDR`. A bind failure leaves both the data
directory and provider settings untouched.

Browsers offer encryption only over HTTPS or on the computer the worker runs on. At a plain
address such as `http://nas:8420` the worker decrypts files from encrypted S3 sources and
streams them, so reading and playing work but use the worker's bandwidth. Importing to an
encrypted source needs HTTPS or the desktop app.

On first start with managed PostgreSQL, Prism creates a private directory
beside the future `pgdata` and renames it to `pgdata` after `initdb`
succeeds. If initialization stops, restart the worker with the same data
directory. A power loss or forced exit can leave a `.prism-initdb-*`
directory. Prism ignores these on restart and never uses them as backups.

A pre-existing `pgdata` directory stays in place, including a separate
mount. If you supplied an empty directory, PostgreSQL initializes it in
place. If an earlier installation left an incomplete database there,
preserve it and check `postgres.log` before attempting recovery. Prism
doesn't replace or empty it. External PostgreSQL uses `DATABASE_URL`
and skips local initialization.

Managed PostgreSQL uses a separate loopback port. If another listener
takes it during startup, Prism tries up to three ports and checks which
server answered before creating a database. For other startup errors,
check `postgres.log` in the worker data directory. Keep that log private.
It can include SQL statements and local paths.

Stop the worker before moving the data directory. On Linux with procfs
and on Mac volumes that support file IDs, managed PostgreSQL can finish
a checkpoint after an unexpected rename. Its reported data directory
may be `/proc/self/cwd` or a `/.vol` path. Use the worker's `pgdata`
directory when inspecting the stopped cluster.

Migrations: `0007_collections_shared.sql`, `0008_movie_series.sql`, `0009_traffic.sql`,
`0010_phase4_ecosystem.sql` (device codes, offline rules, cast links, metrics settings, comic
fields), `0011_cast_receiver.sql` (custom Cast receiver app ID, direct cast links),
`0012_user_item_prefs.sql` (per-item playback speed and skip silence), `0013_profile_state.sql`
(progress, ratings and those preferences per profile, and the device time of each progress write)
and `0016_launch_state.sql` (where each profile was on each device). `0014` and `0015` hold
identification caches, covered in [`IDENTIFICATION.md`](./IDENTIFICATION.md).

---

## TMDB credentials

In **Admin → Settings → Integrations → TMDB**, save a v3 API key or
read access token. Changes apply to new lookups immediately. A request
already in progress can finish with the previous credential. Prism
stores the key encrypted and leaves the edit field blank when reopened.

Choose **Change key → Remove key** and confirm to stop TMDB lookups.
Existing metadata stays in place. New movies can still be filed by
name. Shows can use TVmaze. A nonblank `PRISM_TMDB_API_KEY` overrides
the saved value at every worker start. Update or unset it as well when
rotating or removing a key.

Older workers could include a v3 key in failed lookup URLs returned to
members or written to logs. If your server was affected, rotate the key
with TMDB after updating Prism and replace it in your configuration.
Removing a key from Prism does not revoke it at TMDB.

## 1. Import activity

- `GET /api/v1/admin/activity` (`routes/activity.rs`, `?library_id=` for one library) lists the
  job queue job by job:
  - what the job is, in plain words ("Scanning", "Reading tags", "Identifying", …);
  - what it works on: the file or what it was filed as, the storage or library, with artwork;
  - its state: running, queued, waiting, done or failed, with progress when it's known;
  - for a waiting job, what it waits on: a cloud download, a rate-limited service, another job on
    the same file, a library rescan, a retry, or the paused queue.
  - Running jobs report their step (listing files, reading tags, matching, fetching artwork,
    downloading from the cloud). Recent finished and failed jobs follow.
- A throttled `jobs_changed` server event tells clients to refetch, so the list stays live
  without polling hard. `POST /api/v1/admin/jobs/{id}/retry` retries a failed job.
- Admins see activity at the top of Import (`features/import/activity/ActivitySection`), and
  each library page shows a compact copy for its own jobs. Members don't request admin activity.
- **Files on S3:** the worker reads tags and book metadata from a temp copy under
  `data_dir/tmp/analysis/`, decrypted when the source is encrypted, and deletes it as soon as
  identification ends. Music on S3 is filed by its tags like local music. Video on S3 is probed
  at identification from a sparse copy holding only the first and last 16 MiB (files up to 32 MiB
  are copied whole), so its running time is known without downloading the film. No scrub
  thumbnails are made from that copy.
- Keep the worker data directory on storage that supports file locks.
  Before writing a temporary analysis copy, Prism locks a small ownership
  file alongside it. After a crash the same worker removes abandoned copies
  on startup. It leaves active copies, symbolic links and unmarked files
  from older versions alone. If you suspect a crash before upgrading, stop
  the worker and review old unmarked files in `data_dir/tmp/analysis/`.
  They can contain decrypted media.
- Silent tracks and clips too short for a loudness measurement finish
  analysis without a gain adjustment. Analyzing missing tracks skips them.
- Stopping the worker during a loudness measurement puts the job back in the
  queue without counting a failed attempt. On restart the worker measures the
  track from the beginning. Playback uses only completed measurements.
- A pending online metadata or lyrics lookup also goes back into the queue
  on shutdown. The worker can stop while the provider is unavailable and
  retry the lookup after restart without spending a retry attempt.

### New, renamed and deleted files

Storage finds new files by itself. Prism scans it when the worker starts and once an hour. It also
watches local folders and scans them a few seconds after a copy has finished, or after ten minutes
if files keep arriving. A drive that comes back is scanned within seconds. S3, network shares and
cloud folders may report no changes, so there the interval decides.

- To change the interval or turn automatic scans off, open the library and use the menu next to its
  storage: every 15 minutes, 6 hours or day, or **Scans only on request**. The API takes any
  interval from a minute to a week as `scanning.interval_secs`.
- Migration 0029 turns automatic scans on for existing S3 storage. Each scan of a bucket costs one
  list request per 1,000 files.
- **Renamed or moved files** keep their title, progress and place in playlists. Prism recognizes one
  by its size and its modification time or ETag. If two files match, or the storage encrypts its
  files, the file under the new name is a new title.
- **Deleted files** hide their title from lists, search and Up next. Nothing is removed. When the
  file returns, so does the title, with its progress. A title with another version plays that one.
- An empty folder hides nothing, because it is more likely an unmounted drive.

### Sleep on a Mac

The desktop app keeps the Mac awake while its worker plays to a device, sends a download or receives
an upload, and for five minutes after that. While mpv plays, the display stays on too. Scans and
analysis don't keep it awake. They go on when it wakes. `pmset -g assertions` shows what Prism holds.
A worker that runs without the desktop app leaves this to the system.

## 2. Collections

- **Who sees what.** Every collection is visible to everyone on the server. Each viewer only sees
  items from libraries they can open (`user_library_permissions`), and a collection with nothing
  they can see is hidden. Owners and admins edit a collection; ones Prism made are admin-only.
- **Kinds.** `manual`, `tmdb` (a TMDB box set) and `auto` (a guessed series with a series key).
- **Cover.** A 2×2 collage of the first four visible items' posters, in collection order (one,
  two or three are laid out to fill the frame); an uploaded picture overrides it; an empty one
  shows the collection's color.
  - **Decision: the collage is drawn on the client.** The collection DTO carries `cover`, the
    posters of the first four visible items, computed per request. The client lays them out.
    That way the cover follows every add, remove and reorder, respects each viewer's library
    access (two viewers can see different covers), and there is nothing to cache or invalidate.
    A server-composed image would need one artifact per viewer permission set and a rebuild on
    every edit.
- **Routes.** `/api/v1/collections` CRUD, `PATCH /api/v1/collections/{id}` (name, description,
  picture, color), `PUT /api/v1/collections/{id}/order`, and
  `GET /api/v1/items/{id}/collections` (the collections a title is in, series first).
- **Automatic movie series** (`collections.rs`, behind the "Movie series" switch):
  - A `group_collections` job runs 20 s after movies are identified, on start, when grouping is
    turned on and when a TMDB key is added. It asks TMDB once about the box set of every matched
    movie it never asked about, so libraries identified earlier are grouped too.
  - Without TMDB, or for movies TMDB doesn't put in a box set, a conservative heuristic groups
    numbered sequels under their base title ("Toy Story 2", "Rocky II", "Dune: Part Two",
    "John Wick: Chapter 3") and movies that share `collection_name`. The number must end the
    title and be 1–12, and the series must start at film 1 or 2 with at most one film missing.
    Alien/Aliens, Se7en, Apollo 13/Apollo 18, Super/Super 8 and 2001 stay apart (unit tested).
  - Two or more movies make a series. TMDB's box set wins over a guess. Series list movies in
    release order.
  - A deleted automatic collection stays deleted: `dismissed_collections` remembers it through
    rescans and regrouping.

## 3. Movies

- `GET /api/v1/watch/movies` sorts (title, year, date added, rating, runtime) and filters
  (unwatched, genre, decade, library) on the server, a page at a time, and returns the genres and
  decades on offer. The web grid loads more as it scrolls; the toolbar's choices are remembered
  per viewer.
- The other full lists take `offset` and `limit` (at most 1000, which is also the default). A page
  shorter than `limit` is the last. They are `GET /api/v1/watch/items?kind=series` and
  `?kind=podcast_episode` for shows and video podcasts, `/api/v1/read/items?format=epub|pdf|comic`
  for books, and `/api/v1/listen/items`, `/listen/artists`, `/listen/genres` and
  `/api/v1/podcasts/episodes`. The `/home` routes return only the newest titles, and Read's
  `book_counts` counts them all.

### Subtitle files next to videos

A scan files `.srt`, `.vtt`, `.ass` and `.ssa` files as subtitles of the video they sit next to.
Name them after the video, with the language and flags after it:

```
Movies/Heat (1995)/Heat (1995).mkv
Movies/Heat (1995)/Heat (1995).en.srt           English
Movies/Heat (1995)/Heat (1995).fr.forced.srt    French (Forced)
Movies/Heat (1995)/Heat (1995).eng.sdh.srt      English (SDH)
Movies/Arrival (2016)/Subs/English.srt          the only video in Arrival (2016)/
```

Languages can be two-letter codes, three-letter codes or English names. `forced`, `sdh` (or `cc`,
`hi`) and `default` set the flags. An uploaded subtitle joins its video the same way when the
video is already there. Subtitles on encrypted S3 are decrypted when served. Browsers and
Chromecast get SRT and WebVTT; the desktop app's mpv engine also reads ASS.

### Captions inside a video file

Browsers and Cast receivers can also choose SRT, `mov_text`, WebVTT and ASS tracks stored in the
video itself. ASS arrives as plain text. Image captions (PGS, VobSub) are not offered there; mpv
shows them. Flags and language come from the file. If two tracks would have the same name, the
list adds the track's title or a number. The track a file marks as its default starts on, unless
several have that mark or the viewer turned subtitles off for the series.

- The worker reads a track the first time someone chooses it. For MKV that means reading the
  whole file, which can take minutes for a large film on slow storage and counts as storage
  traffic on S3. Playback does not wait for it. Two tracks are read at once at most, outside the
  conversion limit. Viewers of one track share a read. It stops 10 seconds after the last one
  leaves, or after 20 minutes.
- The text is cached under `tmp/subtitles` in the data directory, up to 64 MiB. Tracks not used
  for 30 days are removed. A replaced file is read again. Deleting the directory is safe.
- `GET /api/v1/subtitles/{file_id}/{stream_index}` returns WebVTT, or `202` with `Retry-After`
  while the worker is still reading. The rules for sidecar subtitles apply.

## 4. People

### Admin user page (`/api/v1/admin/users/{id}…`, admins only)

- **Role and status.** `PATCH /api/v1/admin/users/{id}` changes the role, disables or enables,
  resets the password, and sets the max bitrate and content rating (`null` clears a limit; a
  missing field keeps it).
  - The owner (`users.is_owner`) can't be demoted, disabled or deleted. Nobody can demote,
    disable or delete themselves.
  - Disabling a user or resetting their password signs them out everywhere.
  - Bitrate caps start at 64 kbps; ratings must be known ones; passwords are at least 8
    characters.
  - Playback uses the lowest account, profile and device cap. Clients send bits per second
    or `null` for automatic quality. The worker rejects smaller values than 64,000, including
    zero. A capped session transcodes audio or video of unknown bitrate instead of guessing
    that the original will fit. Books and comics do not need an encoder.
  - The worker checks account and profile limits again on original file requests, including
    ranges, S3 renewals and each HLS asset. If the original or the old encoding plan no
    longer fits, reopen playback to use the new limit. The worker returns `403` for these
    requests and `401` for Cast receivers. It can't revoke an S3 URL already issued.
- **Libraries.** `GET`/`PUT …/permissions` (exists since phase 1), shown as one choice per library:
  No access, View, Download, Manage.
  - Detaching a source stops new requests for its files through that library, including
    ranges, subtitles, HLS assets, Cast and link renewals. Offline plans and the car's
    Downloads list stop offering those files. Other libraries using the same source
    keep working. Reattach the same source to restore the files without losing item IDs
    or progress. Detaching does not delete the originals, recall bytes already downloaded
    or invalidate a previously signed S3 URL before it expires.
  - Uploads need the main profile and Manage (`read_write`), or an admin or owner account.
    Even admins need a writable source attached to that library with uploads enabled.
    `GET /api/v1/uploads/targets` lists those destinations without paths or credentials.
    Import selects the library's default if available, otherwise the first allowed source
    by priority. If access changes after you add files, the queue stays put and you must
    select a valid destination before uploading.
    If a client specifies only the source, the worker binds the session to the first allowed
    library by priority, then attachment time and library ID.
  - Each browser Import queue identifies up to four files and uploads up to two at a time.
    Remove a queued file to skip it before the worker creates a session. The browser
    sends raw file slices or encrypts the next part as needed. It doesn't load the
    whole batch into memory before starting.
  - The phone apps copy each file first, then upload one after the other, also in the
    background and after the app was closed. A copy needs as much free space as the file. If
    there isn't enough, the file uploads while Import stays open. How long iOS lets an upload
    run in the background is up to iOS. Since iOS 26 it shows the progress and keeps going.
  - If the network, the worker or S3 goes away, the file shows **Waiting for connection**
    and Import tries again by itself after 1, 2, 4, 8 and 16 seconds, then every 30. It
    tries at once when the browser is back online or you return to the tab. It continues
    after the last part that S3 or the worker confirmed and gets a new link for the next one.
    HTTP 408, 425, 429 and 5xx count as an outage, except 501 and 507. If the worker keeps
    answering 500 for about eight minutes, Import asks you.
  - Import also asks if access was removed, the destination is full, the upload expired or
    someone cancelled it. Other files use the slot until you choose **Retry** or **Cancel**.
    A file that changed or disappeared on your computer has to be added again.
  - You can leave Import and come back in the same tab. **Cancel** asks
    the worker to discard the unfinished transfer, even if you lost Manage access.
    If cancellation fails, retry it or **Dismiss** to leave cleanup to the worker.
    If the file may already be saved, retry confirmation instead of adding it again.
    Reloading, signing out or changing profiles or servers clears this in-memory
    queue. Unfinished sessions on the worker remain until cancellation or expiry.
  - Uploading the same name keeps both files. Import shows the saved path, for example
    `Movies/Film (2).mp4`. An open upload also reserves its name. If another writer takes
    that path before completion, the worker returns 409 rather than replacing the file.
    Cancel that session and start another upload to get a new path. S3 must support
    conditional writes (`If-None-Match: *`) on multipart completion.
  - For a local folder, send one nonempty `PATCH` at a time with `Upload-Offset` set to
    the next byte. The default chunk is 5 MiB, with a 16 MiB maximum. After a disconnect
    or offset conflict (409), `HEAD /api/v1/uploads/{id}` returns the committed offset.
    Resume there, even after a worker restart. Before Import repeats a chunk it checks
    the offset, using the relay if the worker is unreachable, and skips a committed chunk.
    Any other offset stops the upload. An empty local file needs no PATCH. Finish only
    after sending the declared length. Local completion also accepts `expected_blake3` as a 64-digit hex digest.
    If the staging file lost bytes or the digest differs, cancel and start again.
    The worker reads the staged file once to record its own digest before moving it.
    If the move succeeded but the catalog save failed, retry `/complete` on the same
    session. The worker checks that the stage is gone and the saved file still has
    the same length and digest. It never overwrites a replacement.
  - For S3, grant the worker `s3:ListMultipartUploadParts` and `s3:AbortMultipartUpload`.
    Expose `ETag` in bucket CORS. Use `chunk_size_bytes` to split the stored bytes, including the
    encryption header and tags. The default grows beyond 5 MiB to fit 10,000 parts.
    Number parts from 1. Only the last can be short. A single direct PUT of the entire
    file also works if the bucket accepts it. A raw empty file needs one empty PUT.
    Send each part number and its current ETag to `/complete`. On 409, re-upload missing
    or incorrect parts and retry with the updated receipts. The worker checks S3's part
    list without downloading the file. If you use `PATCH` instead, keep each part within
    16 MiB. After the worker acknowledges all bytes, you can omit receipts. To switch
    between direct PUT and `PATCH`, cancel and start a new session.
  - If S3 finished the upload but the worker couldn't save the catalog entry, retry
    `/complete` with the same session and receipts. The worker checks the object's
    `prism-upload` metadata, length and ETag without downloading it. The bucket must
    preserve custom metadata and allow `HeadObject` (`s3:GetObject`). Older sessions
    without a marker can still upload parts, but Prism won't adopt an existing object
    based on its name and size alone.
  - If the connection drops while you finish an upload, repeat `POST /api/v1/uploads/{id}/complete`
    with the same checksum and part receipts before the session expires. Don't create a
    second upload. The worker returns the original 201 and IDs if it already finished,
    even after a restart. It resumes unfinished catalog work without rewriting the file.
    A changed request, missing file link or completed upload from before the receipt
    migration returns 409. Check the destination before starting over.
  - The worker checks the uploader and destination again on resume, part signing and finish.
    Removing the grant or detaching the source stops the upload. A session with no library
    cannot switch to a different one. Start a new upload instead. The uploader or an admin
    can cancel an unfinished session after revocation or expiry.
  - Removing a source or deleting an uploader returns 409 while an upload needs its
    staging data or encryption key. Admin shows the oldest unfinished upload. Let it
    finish or choose **Cancel upload…** and confirm to discard its partial file. If
    the reply is lost, **Retry cancellation** targets the same upload. Start removal
    again when ready. To revoke access immediately, disable the account instead.
    The `blocking_upload` field contains `upload_id`, `relative_path`, `username`,
    `source_name` and `expires_at`. Use `DELETE /api/v1/uploads/{id}` to cancel by
    API. If the file was already published, retry completion instead. For an expired
    session, wait for cleanup. Confirming key deletion doesn't bypass this protection.
  - To repeat `POST /api/v1/uploads` safely after a lost reply, send a UUID of your own as
    `upload_id`. The same ID returns the same session instead of reserving a second name.
  - The worker answers 503 `storage_unavailable` while it can't reach S3 and 507
    `storage_full` when the destination has no space left.
  - Upload sessions expire 24 hours after their last progress: a saved `PATCH` chunk or a
    request for a part's link. At startup and once a minute the
    worker queues up to 64 expired sessions for cleanup. Each job removes only that
    session's staged file or S3 multipart upload. Pausing jobs delays cleanup. A storage
    failure leaves the session open for cancellation, not for resuming an expired transfer.
    Names stay reserved until cleanup finishes. If the local drive or S3 already
    published the file, cancellation returns 409. Expiry saves the matching object
    and any encryption key, then scans
    the source using its current library attachments. It doesn't replay manual matches.
    After four failed attempts, restore storage access and retry **Cleaning up uploads**
    in Import activity. You can also repeat `DELETE /api/v1/uploads/{id}`.
  - A shared source makes the file visible in each attached library. The uploader's chosen
    match and the item IDs returned at completion apply only to the selected library.
- **Devices.** `GET …/sessions` lists live sign-ins (one row per refresh-token family: device,
  platform, IP, signed in, last seen, profile). `DELETE …/sessions/{id}` signs one out;
  `DELETE …/sessions` signs out all.
  - `last_seen_at` is touched by authenticated requests at most once a minute.
  - Refresh tokens are single-use. If two requests use the same token, only one can
    succeed. The second signs that device out, including the new token and relay key.
    Clients should share one refresh request. Other sign-ins are unaffected.
    If the direct connection drops during refresh, the shared client won't
    automatically resend that token over the relay. If the worker rotated
    the token and the reply was lost, you may need to sign in again.
  - A network error or temporary worker failure during refresh leaves this device
    signed in with its offline copies. A rejected refresh (401 or 403) signs it
    out and requests the same local cleanup as signing out manually. Responses
    from a previous sign-in cannot replace the current credentials.
- **Profiles.** `GET/POST …/profiles`, `PUT/DELETE …/profiles/{profile_id}`: the same rules as
  managing your own.
  - If another request changed the active profile during a switch, the worker returns
    `409`. Reload the profiles and select again with the required PIN or password.
  - Watch Together membership belongs to the profile that joined. To join the same
    room with another profile on this account, leave it from the original profile.
    The worker checks the session, profile, library access and rating limits on
    open connections, including when nobody is chatting or using the controls.
    When the host leaves or deletes their profile, the earliest remaining member
    takes over. If nobody remains, the room closes and its invite expires.
    The worker saves membership, host, control and closure changes in Postgres
    before announcing them. If the write fails, the old permissions stay in
    effect. Restore database access and retry the change.
  - Notes, highlights and bookmarks belong to the active profile. Export them
    from that profile before deleting it. Migration `0025` keeps the existing
    owners and removes a profile's annotations when you delete the profile.
    Older workers reassigned notes to the main profile on deletion. The upgrade
    cannot distinguish those notes from the main reader's own notes.
    Clients can include a stable UUID in `client_id` when creating an
    annotation and the author's profile ID in `expected_profile_key`
    (the user ID for main). Retry the same save with both values. A
    repeat returns the current annotation, including its deletion marker
    if deleted. For edits, send the original `updated_at` value as
    `expected_updated_at` in the PATCH body or DELETE query. Keep its
    full precision. A stale revision returns HTTP 409. Clients omitting
    these optional fields retain the original behavior.
    The shared client keeps unsynced edits in browser local storage under
    the server, user and profile. Replay waits for the worker to confirm
    the current profile. A missing reply can cause a second request with
    the same ID or revision. Check the saved note before treating a retry
    conflict as a failed save. A browser's local drafts are outside worker
    backups. On shared devices, sync or export drafts before clearing site
    data. Signing out does not erase unsynced text from browser storage.
  - Bookshelves belong to one profile. Migration `0026` keeps existing shelves,
    order and membership on main because the previous schema did not record
    the profile. Two readers can now reuse the same shelf name. Removing a
    profile removes its shelves and leaves the source files intact.
  - Deleting a profile signs out devices using it, including car companions. It ends
    their Cast links and stops their open transcodes. Other profiles stay signed in.
    If you deleted a restricted profile before migration `0017`, sign out its devices
    from the sessions list. Older workers could leave them on the main profile, and
    the upgrade cannot tell those sessions apart from ordinary main sign-ins.
- **Activity.** `GET …/activity`: 30-day stats (plays, watched, listened, pages read, finished)
  and recent history across all profiles. This admin view includes plays from libraries
  the user can no longer access.
- `DELETE /api/v1/admin/users/{id}` deletes a user. If unfinished uploads prevent
  deletion, disable the account to revoke access immediately. An admin can still
  cancel its unfinished uploads.

### Your own profile

- `PATCH /api/v1/me` (name, picture, color), `POST /api/v1/me/password` (needs the current
  password; signs out your other devices), `GET /api/v1/me/sessions` and
  `DELETE /api/v1/me/sessions/{id}`, `GET /api/v1/me/activity`.
- A sub-profile sees only its own plays. The main profile sees plays across the account.
  Both views exclude titles the viewer can no longer access. This applies to recent
  history, activity totals, listening charts, reading goal progress and smart playlist
  rules for play count and last played. Reading targets are shared across the account.
  Only the main profile manages devices and the password.
- Sharing a playlist doesn't grant library access. Counts, duration and the cover mosaic
  reflect what the current profile can see. Editors can remove and reorder those entries.
  Hidden entries keep their places. If access changes while editing, reload the playlist
  before trying again.
- Progress, ratings and each title's speed and skip silence belong to the profile, so every
  profile has its own Continue Watching, resume points and ratings. The main profile kept what the
  account had before profiles had their own. Admin and account settings stay on the user.
- **Newest wins.** Each progress write carries the time it was made on the device. The worker
  keeps it only if it isn't older than what it holds, and otherwise answers `stale: true` with the
  newer position, so a phone or car that syncs late can't rewind a newer spot. A device clock
  ahead of the worker's counts as the worker's time. Writes made offline wait on the device (in
  local storage on the web and in the apps, in a file for CarPlay and Android Auto) and are sent
  oldest first, only for the profile that made them. The shared web client waits for
  the worker to confirm the active profile before replay. It includes `expected_profile_key`
  on each save (the account UUID for main, otherwise the profile UUID). If a switch
  overtakes a save, the worker returns 409 `progress_owner_changed` and the client keeps
  the write for the original profile. The session still determines access and ownership.
  Older clients can omit the key but can't detect this race.

### Live updates

`GET /api/v1/ws` sends each signed-in session only the events it may see (`events.rs` works out
each event's audience once; `routes/ws.rs` checks it per socket):

- Progress and bookmarks go to the profile that made them.
- Scan and file events go to people who can open one of the storage's libraries. Item events
  (identified, processing, markers) go to people who can open the item's library, and a Kids or
  parental profile gets them only for titles its limits allow, and never file names.
- Playlist changes go to the owner and collaborators, or everyone for a public playlist.
- Jobs, uploads, transcodes and relay status go to admins on their main profile. The uploader's
  main profile also receives upload progress.

Each socket rechecks who it belongs to every 5 s, so a profile switch, a new library or a changed
permission applies without reconnecting. Signing out closes it with code `4401`. Clients reconnect
by themselves (1 s, doubling to 30 s) with a fresh token.

### Presence

- The users list shows each person's status: watching now (a progress heartbeat in the last two
  minutes on an unfinished title), active (seen in the last five minutes), last seen, or
  disabled.

## 5. Admin dashboard

Admin → Dashboard is the Admin mode's first section. Every endpoint checks for an admin on the
server.

- **Now playing** (`GET /api/v1/admin/dashboard/now-playing`): built from facts, not guesses.
  - Progress heartbeats (`PUT /api/v1/progress/{item}`) in the last two minutes, for video, music
    and audiobooks. A row whose last heartbeat is over 20 s old shows as paused.
  - Live transcodes from `TranscodeManager`, joined to the playback decision recorded when the
    session opened (`LivePlayback` in `dashboard.rs`): direct, S3 direct or transcode (remux,
    audio or video), the bitrate, the device, and whether the request came through the relay.
  - If a conversion fails after playback opens, **Failed** shows the reason for up to two
    minutes, even before the first heartbeat. It doesn't count as active. A new session or
    another active conversion for the same person and title takes precedence.
  - `POST /api/v1/admin/dashboard/streams/{session_id}/stop` ends a live transcode (404 when it
    isn't live). Direct plays have no server session to stop.
- **Traffic accounting.**
  - `count_traffic` middleware wraps every response tagged with a `TrafficTag` (user, library,
    kind): stream (ranged reads), download (whole files, book exports), transcode segments and
    artwork. A `BodyCounter` counts bytes as the body is actually sent, reporting every 4 MiB and
    when the body is dropped, so a cancelled stream counts what went out.
  - `ViaRelay` is set on requests that arrive through the relay tunnel, so relay bytes are kept
    apart.
  - Counts live in memory and are flushed every 30 s (and on shutdown) as hourly rollups into
    `traffic_hourly`, upserted in one statement. Rows older than 90 days are dropped on flush.
    A failed flush puts the counts back for the next try.
  - Artwork and exports without a library or user use the nil UUID ("Artwork and exports") so
    the primary key stays plain.
- **Summary** (`GET /api/v1/admin/dashboard?range=24h|7d|30d`): bytes over time (hourly for 24h,
  daily otherwise, empty buckets included), bytes by person and library, relay bytes, plays and
  time played per library and person, the top five movies, shows, albums and books, and the last
  30 plays from `play_history`.
- **Health** on the page reuses library storage stats and the import activity feed.

## 6. Backups and the `prism` command line

`crates/prism-cli` builds a `prism` binary (`cargo build --release -p prism-cli`). It reads the
same `PRISM_DATA_DIR` (default `.prism-data`), `DATABASE_URL` and `PRISM_MASTER_KEY_HEX` as the
worker. Passphrases come from `--passphrase-file`, then `PRISM_PASSPHRASE`, then a prompt.

- **`prism backup create -o worker.prismbak`** works while the worker runs. The file holds a
  `pg_dump -Fc` of the database, the master key, artwork (leave it out with `--no-artifacts`) and
  a manifest. Before dumping it checks the key actually opens this database by unwrapping the
  worker's identity key, so a mismatched `master.key` fails here instead of at restore.
- **`prism backup verify worker.prismbak`** decrypts everything, checks each file's BLAKE3 against
  the manifest and lists the dump with `pg_restore -l`.
- **`prism backup restore worker.prismbak --data-dir new-data`** needs an empty data folder and an
  empty database. Prism unpacks the backup privately on the destination volume. It restores the
  database in one transaction before installing artwork and `master.key` (mode 0600). A rejected
  SQL command rolls back the database and leaves the folder empty for retry. Keep space for the
  unpacked backup and the restored cluster. If newer PostgreSQL tools send an unsupported
  `SET transaction_timeout` to an older server, Prism uses `psql` from the same tools directory
  and temporary space for the expanded SQL. Only that setting is removed. Check the target
  PostgreSQL log for the underlying error if restore fails. Start the worker on the restored
  folder with the same database setting. People can sign in with their old passwords and
  open encrypted S3 files as long as the original storage is available.
- **`prism keys export -o kek.prismkey`** / **`prism keys import kek.prismkey`** escrow the master
  key on its own. `prism keys show` prints its fingerprint (the first 8 bytes of its BLAKE3) to
  compare copies. Import refuses to replace a different key unless given `--force`.
- **`prism db inspect`**: PostgreSQL version, applied migrations and row counts per table.
- **`prism scan --offline <dir>`**: what the scanner would make of a folder (kind, title,
  artist or year, episode numbers, ambiguous names that would wait in Pending), without a worker.
  It only reads. Add `--names-only` to skip opening files. Comic series and issue numbers still
  come from file names, but issue subtitles and writers from `ComicInfo.xml` need a full scan.
  A generic name such as `ebook (2).epub` shows as untitled in a names-only scan. Run without
  `--names-only` to see whether the file provides a title before identifying it by hand.
  Both modes recognize [ebook credits](./IDENTIFICATION.md#2-the-file-name) like `An Island by Robin Lake.epub`.
  Only a full scan checks for conflicting embedded or Calibre metadata first.
  For an untitled ebook with a valid ISBN, the CLI prints the number the worker can look up.
  The offline scan itself never contacts Open Library.
- **`prism status`**, **`prism jobs`**, **`prism rescan [--source <name-or-id>]`** talk to a running worker
  (`--url`, `--username`/`--password` or `--token`, or `PRISM_URL` and friends).
  `prism rescan` tries every selected source, prints each result and exits nonzero if any
  failed. Check **Admin → Libraries** for offline locations. Restore access and run
  `prism rescan --source "Archive"` to retry just that location. This is **Scan**, not
  **Rescan all**: it doesn't redo identification for unchanged, finished files.
  An online source means Prism could list it. If `prism jobs` reports read failures, check
  the worker's file permissions or S3 `GetObject` access and free space for temporary files.
  For decryption failures, check the original encrypted file and its key backup. Don't remove
  the source to retry. After fixing access, use **Rescan all** to revisit matched files.

**The sealed format.** Backups and key files start with a 48-byte header: magic `PRSMSEAL`,
version, kind (backup or key), the Argon2id cost (64 MiB, 3 passes by default) and salt, and the
payload length. The rest is a PrismCrypt v1 stream (AES-256-GCM, 1 MiB chunks) keyed from the
passphrase, so a wrong passphrase or a flipped byte fails with "wrong passphrase, or the file is
damaged" and nothing is written. Keep the passphrase somewhere other than the backup: without it
the file can't be opened, and without the master key encrypted S3 files can't be read.

## 7. Prometheus metrics

`GET /metrics` serves OpenMetrics text for Prometheus. It is off until an admin turns it on in
Admin → Server → Integrations → Prometheus metrics (`PUT /api/v1/admin/settings/metrics`).
Turning it on mints a scrape token and shows it once; only its BLAKE3 hash is stored
(`worker_config.metrics_token_hash`). "New token" (`POST /api/v1/admin/settings/metrics/token`)
retires the old one. Off: 404. On, without the token: 401.

| Metric | What it counts |
|---|---|
| `prism_http_requests_total{method,route,status}` | Requests by route template (`/api/v1/items/{id}`, never the raw path) |
| `prism_http_request_duration_seconds{method,route}` | Latency histogram, 5 ms to ~10 s. The private HLS route includes playlist requests that wait for a segment |
| `prism_bytes_served_total{kind,via_relay}` | Bytes sent: `stream`, `download`, `transcode`, `artwork`; relay apart |
| `prism_jobs_finished_total{job_type,result}` | `succeeded`, `failed`, `retry`, `requeued`, `cloud` |
| `prism_jobs{job_type,state}`, `prism_job_queue_depth` | Queued, running and failed jobs right now |
| `prism_transcodes_active`, `prism_watch_party_rooms` | Live transcodes and open Watch Together rooms |
| `prism_db_pool_connections`, `prism_db_pool_idle_connections` | The worker's PostgreSQL pool |
| `prism_library_bytes{library,library_id}`, `prism_library_files` | Storage per library (recomputed at most once a minute) |
| `prism_build_info{version}` | Always 1 |

Counters start at zero when the worker starts and count whether or not scraping is on; static
web files (the fallback route) aren't counted. A scrape config (the dialog shows one filled in):

```yaml
scrape_configs:
  - job_name: prism
    scheme: http
    metrics_path: /metrics
    authorization:
      credentials: <scrape token>
    static_configs:
      - targets: ["192.168.1.20:8420"]
```

## 8. Comics

Read takes `.cbz`, `.cbr` and `.cb7` files as books, from a folder or through Import All.

- **Format:** the scanner reads the first bytes, so a `.cbr` that is really a zip (common) is
  filed and read as a CBZ. The item's format says what the file is, not what it's called.
- **Metadata:** `ComicInfo.xml` gives the series, number, title, writer, year, right-to-left
  (`Manga=YesAndRightToLeft`) and double pages. Without it, the series and number come from the
  file name (`Starfall Rangers 002.cbr`). The first page is the cover. Pages are the archive's
  images in natural order (`page2` before `page10`); `__MACOSX` and dot files are skipped.
- **Reading CBZ:** the browser reads the zip's directory and then each page with ranged reads,
  from the worker stream or straight from S3. On encrypted S3 it decrypts in the browser, so
  the worker sends 0 media bytes.
- **Reading CBR and CB7 online (exception to 0 worker bytes):** RAR and 7z archives are often solid and
  have no index to read pages from, so the worker extracts them. The first page request extracts
  every page in one pass into `data_dir/tmp/comics/`; an encrypted S3 file is decrypted on the
  worker for this, and plaintext never goes back to S3. Extractions untouched for six hours are
  deleted. To keep encrypted comics off the worker, store them as CBZ.
- **Reading offline.** For CBR and CB7, the worker packs the scanned pages into an
  uncompressed ZIP and leaves the source archive intact. The device budget counts
  the ZIP size. Prism uses the scanned page sizes or measures the finished ZIP
  when needed. CBZ downloads use the original file.
- **Scanning encrypted S3 books:** after an upload to encrypted S3, the worker decrypts a temp
  copy of the book (any format) to read its metadata, then deletes it.
- **RAR license:** RAR support uses the [`unrar`](https://crates.io/crates/unrar) crate, which
  bundles RARLAB's UnRAR source. Its license allows extracting RAR files, not creating them or
  rebuilding the RAR compression algorithm; Prism only extracts. 7z uses `sevenz-rust2`
  (Apache-2.0).

## 9. Casting

`POST /api/v1/cast/links` mints a token for one `media_file_id`. It expires after four
hours or when the sender's session expires, whichever comes first. Refreshing the session
doesn't extend an existing link. `cast_links` stores only the token's BLAKE3 hash.
Receivers use only that token: no bearer header.

- `/api/v1/cast/stream/{token}` serves the file with `Range` support, or
  `/api/v1/cast/hls/{token}/index.m3u8` when the receiver needs a transcode.
- `/api/v1/cast/poster/{token}` serves the artwork, and `/api/v1/cast/subtitles/{token}/{file_id}`
  serves each of the item's sidecar subtitles, and the text tracks inside its file, as WebVTT.
- Closing the cast, signing out or switching profiles on the sending device ends the link.
  The receiver gets `401` on its next request. Switching back does not restore the link.
  Refreshing a sign-in or selecting the same profile keeps the cast playing. Other sign-ins
  are independent. Only the same account and profile can call `DELETE /api/v1/cast/links/{id}`.
- A link lasts four hours. When it runs out, or the worker cleared a paused conversion, the app
  that started the cast makes a new one and the TV goes on where it was. That needs the app open.
- When you cast a show, the next episode plays on the TV. The browser stays paused even if
  its copy finishes loading first. Stop returns to the TV's last position. Press Play to
  continue on this device.
- If the current rating limit hides the title, every receiver route returns `401`. The
  worker cannot recall media already buffered or a presigned URL already on the receiver.

**Google's Default Media Receiver and AirPlay** (an exception to 0 worker media bytes): these
receivers can't send headers or run PrismCrypt, so they play the worker URL, and the worker
decrypts encrypted S3 files for the length of the cast. For AirPlay this applies to Safari and
the macOS app, where the receiver fetches the media. The iOS app sends its audio to the
receiver itself, so the phone keeps decrypting and the worker sends nothing extra. Each track
gets its own link; the previous one is revoked when the queue moves on, and the last one when
AirPlay ends.

**Prism's Cast receiver.** The worker serves a Cast receiver page at `/cast-receiver/`. When a
receiver app ID is set, senders launch it and ask for a `direct` link. A link is `direct` when the
file is on S3 and plays on a Chromecast as it is. The receiver then calls
`GET /api/v1/cast/direct/{token}`, which returns a presigned S3 URL and, for encrypted files,
the file's key. The URL expires within two hours and no later than the link or sender's
session. The worker rounds the expiry down to a whole second and returns `401` if less
than a second of authorization remains. If a cast ends or a shorter deadline would make
the signed URL outlive the cast, the worker returns `401` without the URL or key.
The receiver reads the bucket directly and decrypts PrismCrypt ranges in the receiver tab.
The local media URL contains neither the signed link nor the key. The tab stops serving it on
replacement, stop, end of playback, fallback or credential expiry. This doesn't remove bytes
already buffered by the player.

If local streaming can't start, only encrypted objects up to 2 MiB can use a whole-file blob.
Larger objects go straight to the worker stream. If direct playback fails, the receiver retries
once through the worker at the current position, preserving pause. The sender shows the delivery
method and the reason for fallback. Local files and transcodes always use the worker stream.
As with direct browser playback, bucket CORS rules must allow the worker's origin.

**Setting the app ID.** Admin → Server → Integrations → Chromecast receiver takes the 8-character
app ID (`PUT /api/v1/admin/settings/cast`). `PRISM_CAST_APP_ID` sets it from the environment; the
Admin setting wins when both are set. With neither, casts use the Default Media Receiver as before.
`GET /api/v1/cast/config` tells senders which one to launch.

To get an app ID (not done in this repo):
1. In the [Google Cast SDK Developer Console](https://cast.google.com/publish), add a **Custom
   Receiver** application.
2. Give it the receiver URL the dialog shows (`https://<your worker>/cast-receiver/`). Published
   receivers must be served over HTTPS at an address the Chromecast can reach.
3. Until the app is published, register each Chromecast's serial number in the console as a test
   device.
4. Paste the app ID into the dialog, or set `PRISM_CAST_APP_ID`.

## 10. TV sign-in with a code

TVs and other devices without a keyboard sign in with a code (RFC 8628 style):

1. The TV calls `POST /api/v1/auth/device/start` and shows an 8-character code such as
   `KJ4M-T7QX` plus a QR code for `/?link_code=KJ4M-T7QX`. Only a BLAKE3 hash of the secret
   device code is stored.
2. Someone signed in opens Settings → General → Link a TV or device (or scans the QR code),
   checks the code with `GET /api/v1/auth/device/lookup` and approves or denies it with
   `POST /api/v1/auth/device/approve`. They can pin the TV to one of their profiles, such as a
   Kids profile, so the TV session gets that profile's limits. Deleting that profile
   before the TV collects its tokens expires the code. Start again with a new code.
3. The TV polls `POST /api/v1/auth/device/token` every 2 seconds and gets `pending`,
   `slow_down`, `denied`, `expired` or, once, `approved` with its tokens.

Codes expire after 10 minutes and work once. Each IP can start 15 codes a minute; polling faster
than every 800 ms answers `slow_down`. Only the approving user's account is signed in on the TV.

## 11. Offline plans

Each signed-in device keeps rules for what it holds offline: the next N unwatched episodes of a
show, the audiobook in progress, a playlist, the latest N episodes of a podcast, a bookshelf,
and a storage budget (`/api/v1/offline/devices/{device_id}/rules`). The worker evaluates them:
`GET /api/v1/offline/plan?device_id=` returns the files to hold in rule order, cut to the
budget and to what both the device's profile and the asking session may play. The plan carries
no keys. Devices report what they hold with `POST …/report`. Settings shows the file count and
space used.

Only the profile that registered the device can request its sync plan,
download a file or report holdings. Other profiles get a 404. Settings
adds `&preview=true` to the plan request so main can inspect a child's
device. That preview can omit private rules. Applying it to the vault
would remove files the child still wants. Older clients must switch to
the device's profile to see its plan.

For a `restricted` skip, both `item_id` and `title` are null, even when main
views a child's plan. A visible item skipped for storage budget or a
missing file retains its ID and title.

A bookshelf rule requires the active profile and the registered device to
belong to the shelf owner. When managing another profile's device, main sees
**Bookshelf unavailable** and its preview omits those books. Switch to that
profile to manage the shelf. For a child device with a pre-upgrade rule on
a main shelf, create a shelf under the child profile and replace the rule.

For members, **View** allows playback. Offline plans also require **Download**
(`can_download`), independently of write access. Owners and admins have access to all
libraries, subject to profile limits. The worker excludes libraries without Download
before applying item counts. It ignores entries in new reports that the device cannot
hold.

Desktop and phone apps request each download with
`POST /api/v1/offline/devices/{device_id}/download`, sending `item_id` and `media_file_id`.
Encrypted S3 originals come straight from the bucket. For CBR and CB7 on any
storage, the worker sends the ZIP described in [Comics](#8-comics). It also
sends files from local folders and unencrypted S3. These worker downloads need
a direct connection to the worker and cannot go through the relay. The worker
encrypts each version with its own key and issues a private link valid for 12 hours.

The app decrypts and verifies downloads from either source. After an interruption,
phones can resume from the encrypted bytes saved on the device. On desktop,
choose **Sync now** to retry the interrupted file from the beginning.

Rules and budgets decide what to sync. They do not grant access. Before returning the
URL and that file's key, the worker checks the session, registered device, active profile,
Download permission, source attachment, rating and applicable bitrate limit again. A download
does not create a stream in Now Playing or run a conversion. Use matching worker and app
versions: older clients requested playback instead. Revoking Download blocks new download
requests, but cannot recall issued URLs, keys or saved bytes. View still allows streaming.

The worker checks each saved rule again when listing devices or making a plan.
If a playlist goes private, a shelf disappears or a title falls outside the device's
limits, Settings marks the rule unavailable. The API sets `target_unavailable` and
returns neither the target name nor its ID. The rule contributes no files. Remove it
or keep it: enabled rules resume automatically if access returns.

Use **Sync now** on desktop or phone to save decrypted copies in the device's vault.
The web browser can manage rules but has no local vault.

Downloaded titles play without the worker. When it has been out of reach for a few seconds, the app
shows **Downloads** instead of the current page. The same list is under **On this device** in Settings →
Offline. Films, music, audiobooks, EPUB, PDF, CBZ, CBR and CB7 open from there.
Subtitle files and formats the device can't decode still need the worker. New places are kept on the device and sent
when the worker is back. If a title is on the device, players use that copy when the worker is reachable
too. A phone learns the details of titles it downloaded in the background the next time it opens with the
worker in reach.

Desktop downloads write verified chunks to a private temporary file in
the cache. Leave room for the new copy alongside the old one during
repair. Prism publishes the replacement only after checking the complete
response and confirming the initiating profile is still active. Signing
out or switching profiles cancels a pending desktop download. On failure
or cancellation, Prism keeps the existing copy and removes the temporary
download. If the desktop app is killed during a
download, reopen it to clear interrupted copies. Recovery only removes
marked Prism downloads that are no longer locked. It leaves older
unmarked temporary files alone. If the cache filesystem cannot lock or
mark a download, Prism logs a warning and that copy lacks crash cleanup.

If a desktop or phone loses a download or saves only part of it, choose
**Sync now**. Prism compares the file sizes on disk with the plan and asks
for Download permission again for each replacement. On desktop, playback
falls back to the source if the local file has the wrong size. A size check
cannot detect damage that leaves the length unchanged.

If the file sizes do not add up, a file appears twice, or the plan is for
a different device, desktop and phone apps keep their downloads and leave
the last report in place. Try **Sync now** again. A valid empty plan still
removes the copies, for example after pausing the last rule.

Phones can follow their plan with the app closed. Turn on Settings → Offline → "Sync with the
app closed" on the phone. Android runs it with WorkManager about every 6 hours. iOS runs it as a
background processing task when the system allows. It can be limited to Wi-Fi (the default) and
to charging. Interrupted downloads resume on the next run.
Background runs use the phone's companion session ("CarPlay and offline sync" or "Android Auto
and offline sync" in the session list). Revoking that session stops them until the app is opened
again.

If you switch workers, accounts or profiles during a phone sync, the old run stops
when it detects the change. It doesn't retry the old plan. Choose **Sync now** on
the new profile to fetch its plan. A routine token refresh can continue the same
run. Signing out clears the phone's vault, partial downloads, last result and
background schedule. Turn background sync back on after signing in if needed.

If Android reports **Not enough space** on the first sync despite ample free space,
update the app and choose **Sync now**. The phone needs room for the encrypted download
and its decrypted copy while it saves each file. You don't need to recreate the rule.

## 12. Car browse tree

`GET /api/v1/car/browse?node=` feeds Android Auto and CarPlay. The root lists Recent, Playlists,
Albums, Audiobooks, Podcasts and Downloads; folders are `album:<id>`, `playlist:<id>` and
`podcast:<show name>`. It uses the session's libraries and profile limits, so a Kids profile
never sees an album, playlist track or episode above its rating. Downloads lists only files
the active profile's `device_id` reported holding that still have Download access.
Picking something in the car hands the queue to the app's
web player while the app is running.

**Playing with the app closed.** The car can't use the app's session: refresh tokens rotate,
and a replayed one signs out the whole session family. So after sign-in, the app asks for a
second session for the same account and profile (`POST /api/v1/auth/companion`, named "Android
Auto" or "CarPlay" in the session list) and hands it to the native side, which keeps it in the
Keystore or Keychain and refreshes it on its own. The app mints a new one when the server,
account or profile changes and signs it out when the user signs out. A profile switch
clears the previous car login before requesting a replacement. If linking fails, the
app retries when it comes back online. A late response cannot restore the old profile.
The car service opens playback sessions like the web player does. The phone reads
both raw and encrypted audio directly from S3 and decrypts it locally when needed.
Worker streams use the same phone-local address so each range request can carry
a fresh token. If encrypted audio downloads correctly but won't play in the car,
update both the worker and the app. The worker supplies the original media type
for the phone's local stream, including synced copies.

After a long pause, Android Auto and CarPlay renew expired S3 links on the next
read. The player keeps its local URL and position. Synced files need no renewal.
For raw S3, storage must return the exact requested range (HTTP 206) with the
same total size and, when provided, ETag. If the file changed, reopen the track.
If the companion session lost access, restore access before reopening it.

Position goes to `PUT /api/v1/progress/{item}` every 10 s and on
every pause, skip, seek and track end. Both car players start subsequent songs at zero and
keep book and podcast positions. If a file needs conversion, they use the worker's scoped
native HLS link. A seek outside the available audio releases the old conversion and opens
the same file at the requested point. The car shows the full track clock, not the length
of the converted portion. If the link is missing, update the worker.

## 13. Playback links and resume on launch

**Sign-in tokens.** An access token lasts 15 minutes and apps refresh it by themselves.
`PRISM_ACCESS_TOKEN_TTL_SECS` shortens that (10 to 900 s). Films, music and open books
continue across a refresh.

**Link lifetime.** A file played straight from S3 gets a presigned link that lasts two hours.
`PRISM_PLAYBACK_LINK_TTL_SECS` changes that (at least 10 s). Players can request a fresh
link with `POST /api/v1/playback/session/{id}/renew` without opening a new playback
session. The worker re-checks everything a new session would:

- The session must be one this user opened (404 otherwise), on the same profile (403 for another
  profile), for a file delivered straight from S3 (400 otherwise).
- The user must still have access to the library (403), and the profile must still be allowed
  the title (404 after a Kids limit change).
- The original audio or video must still fit the account and profile bitrate limits (403).
- A signed-out session fails sign-in (401). Sessions unused for 12 hours are forgotten (404:
  start a new one). A renewal counts as use.

The worker checks the requesting device, library access, title rating, file attachment
and bitrate again after signing a link or starting FFmpeg. A player that signed out or
lost its profile gets `401`. Switching profiles, losing library access or exceeding a
new limit returns `403`. A hidden title or detached source returns `404`. The worker
withholds the URL and key and removes any unpublished HLS job. Reopen the title on the
current profile to use the new limits. Another signed-in device on the original profile
can still renew an existing link. These checks cannot recall a presigned URL that a
client already received.

When a direct S3 link changes, Watch and Listen keep the same position, speed
and play or pause state. Watch keeps the selected captions or **Subtitles off**.
Desktop mpv also keeps the selected soundtrack and embedded subtitles.
Changing the song, chapter or video cancels the old
session's renewal. Next starts a new song at zero, even while the previous
song's replacement link is loading. Restoring the queue on launch is separate.

When the browser plays a signed S3 URL directly, Watch and Listen request
a fresh link on a media error or after 10 seconds without progress while
waiting for data. They keep the requested start or last good position,
even if the browser reports a paused player before the first frame.
If the replacement also fails before playback advances, Prism stops and
offers a retry. Paused playback with a loaded frame needs no stall recovery.

When the browser decrypts a file itself, 10 seconds without headers or
further bytes cancels the storage read. During opening, that timeout makes
Prism request the same file through the worker, which checks access again.
Closing the player, a readable access denial or an integrity error stops
the open without requesting that fallback.

For signed links loaded directly by the web player or desktop mpv, a network
failure, timeout, HTTP 408, 429 or 5xx gets up to three more renewal attempts,
after 1, 2 and 4 seconds. Bringing the tab to the foreground doesn't bypass the
delay. If the worker refuses access, the retries run out or the player can't
apply the new link, playback stops. After resolving the problem, use **Retry
playback** in Watch or **Play** in Listen. Prism requests a new session at the
last position. The worker checks access again before issuing a link.

**Seek previews.** Unlike posters, the JPEG sprite and WebVTT timeline contain or point
to frames from the video. `GET /api/v1/artifacts/{id}` requires sign-in for both (401).
The worker returns 404 unless the current account and profile can see a title linked to
the preview with a matching, present video in an attached source. Identical copies can
share a preview. These responses use `Cache-Control: private, no-store`. On upgrade,
purge any reverse proxy cache of old previews: earlier responses allowed public caching
for 24 hours. The worker can't recall files a client already downloaded.

**Audio tracks.** Each probed file in `GET /api/v1/items/{id}` lists `audio_streams` with
its default track, codec, channel count and any language and title tags. To select one,
send that file's `media_file_id` and the track's `index` as `audio_stream_index` to
`POST /api/v1/playback/session` or `POST /api/v1/cast/links`. The index counts **all**
streams in this file, including video. An unavailable or non-audio index returns `400`.
Omit the index to use the first audio track marked default, otherwise the first audio
track. Files still waiting for a probe can play automatically without a track list.

The default keeps direct playback when compatible. Choosing another track starts worker
HLS, even for a custom Cast receiver, so the player gets just the chosen soundtrack.
The worker copies compatible streams into fMP4. If it needs to convert audio, it
uses AAC by default or Opus for a client that supports Opus but not AAC.
Video conversion and bitrate limits still apply independently.

In the web player, choose **Audio track** to change soundtracks on a multi-track file.
Changing versions resets the soundtrack to that file's default. If opening a track fails,
**Retry playback** requests the same track and position again.

**Worker HLS.** Each playlist, initialization file and segment requires a valid sign-in for
the account and profile that started playback. The worker checks library access, the title's
current rating and the file's membership again on each request. A successful read counts as
use. Only that profile can stop its session through the player, even after it loses access to
the title. Administrators can still stop a transcode from the dashboard.

While a conversion runs, browsers using hls.js ask for the next segment before it is
finished, with the standard `_HLS_msn` query. The worker answers when the segment is ready, or
after nine seconds. Without this, a film that starts on its first segment can run out just
before the player looks for the second. One conversion holds up to four of these requests and
answers any others at once. Only the request counts as use, not the wait. A reverse proxy has
to allow ten seconds for a response and pass the `Accept` header on. Native HLS players and
relay playback look for new segments once per segment length instead.

If the web player loses access or the worker stops a stream, playback stops
and the player explains why. Choose **Retry playback** in Watch or press
**Play** in Listen to request a new session at the same position. Neither
player restarts a stopped job automatically or restores revoked access.

In browsers using hls.js, Watch and Listen authenticate each request with a
header. If Listen can't play AAC but can play Opus, it tries Opus once after
the format error. A bitrate limit can require conversion even for an MP3.

For native HLS players that can't set headers on every request, the worker
also issues a private link for that conversion. Treat the entire URL as a
secret. Configure any reverse proxy to omit request paths and query strings
from access logs. The link cannot control playback or access other files.
It expires after 12 hours at most. Stopping the conversion, signing out or
switching profiles on that device ends access sooner. Start playback again
to get a new link. Update the worker if the player reports a missing link.
If native browser playback fails, Watch and Listen check that same link once
for the worker's error. If the worker doesn't respond within three seconds,
the player handles the browser error instead. Stop cancels the check.

For native HLS through a relay, update both the worker and relay. Open the
conversion through an authenticated relay connection. Its private URL then
allows a player to read that conversion's playlists and segments without
adding headers. A link opened directly on the worker won't work through
the relay. Reconnecting the same worker restores active links. API clients
must authenticate to the relay again after the tunnel reconnects. Use
HTTPS and omit private playback paths from the relay's proxy logs too.

Keep `X-Prism-Playback-Request` through reverse proxies. If a linked player
loses the direct reply after a conversion starts, it can recover that job
once through the relay within a minute. The worker checks the same sign-in,
profile, file, playback position, conversion settings and current permissions.
It issues a replacement private link and invalidates the first one.

Update the relay alongside the app. When the relay rejects a device before
forwarding a request, it sends HTTP 403 with `X-Prism-Relay-Auth: required`.
Keep this header through any reverse proxy. The app then tries one new
handshake. A worker permission denial passes straight through.

Update the worker and relay together for large file reads. The relay pulls
up to 1 MiB at a time, preserving the requested byte range. The worker
checks access on each read. If access ends during a download, the transfer
stops before the expected length. Discard an incomplete download.

Players open worker files at a private URL for one file, both directly and
through a linked relay. They can read it without account headers and for
longer than an access token lasts. Keep it out of logs. A link opened over
the relay works only there, and one opened directly works only directly.
It lasts up to 12 hours. Signing out or changing profiles ends it earlier.
Restarting the worker ends a relay link. A direct one is stored as a digest
and keeps working, so a film continues after a restart. The worker checks
current access on every read. Closing a player alone does not invalidate
this file URL.

For desktop mpv subtitles, update the worker, relay and app together.
The relay accepts a separate private link for the playing item's subtitle
files. Keep these paths out of logs too. The link cannot open video or
audio. Access ends at 12 hours or earlier on sign-out, profile change,
worker restart or termination of the associated conversion. Library
permissions and file attachment are checked on every read.

When a direct playlist write loses its reply, check the refreshed list before
trying again. A disconnected client cannot tell whether the worker saved the
change. New writes can still use an established relay connection.

Sign in directly with the relay enabled to link a device. The worker sends
key changes to the relay on sign-in and sign-out, and also syncs periodically.
The app tries the worker first. If the direct connection fails, concurrent
reads share one relay handshake. This works after reopening the app if it
can load the interface and still has the saved sign-in. A browser must be
able to load the web app itself before it can use the link.

On phones the shared app uses Keychain or Keystore. Web and desktop store
the link key encrypted in IndexedDB using the current refresh token. The
app encrypts it again when that token rotates. This protects a copy of the
database alone. Scripts with access to the app's local storage and database
can also read the saved sign-in. Use a trusted app origin and HTTPS.
Signing out removes the saved link. If storage is unavailable the current
connection can still work. Sign in directly again if the link is missing
or unreadable after a restart.

Use a relay you trust. It forwards API requests, including account headers.
For direct encrypted S3 playback the app can request and renew the link
through that relay. Audio still travels from storage to the app in encrypted
ranges. The worker can separately read the object for background analysis.
If the worker denies renewal while the browser reads encrypted ranges,
Watch and Listen stop and close the local media URL. After access returns,
choose **Retry playback** in Watch or press **Play** in Listen.

**Unsupported video formats.** Watch tries the original playback decision first.
If the browser rejects the codecs and reports support for VP9 instead of H.264
or Opus instead of AAC, Watch can request one compatible replacement. This
also works when the browser plays sound with no picture, or plays a picture
but reports zero decoded audio bytes for an unsupported AAC track. If the
browser reads the picture dimensions but then reports a decoder error,
Watch requests one video conversion instead of renewing the file link.
This can happen when the browser supports the codec but not the file's
specific profile. Watch keeps the same version, soundtrack, position,
speed and pause state. For direct S3,
choose **Play through worker** to send media through the worker, or cast the
original to a compatible receiver. Worker streams and Watch Together retry
automatically. If conversion also fails, choose another version or browser.
Access denials and integrity errors do not trigger codec retries.

For HLS playback and Cast, FFmpeg reads remote media through a temporary address on
the worker's loopback interface. No extra port needs to be exposed. The worker fetches
up to 512 KiB of plaintext per read, including the necessary whole encrypted chunks
from S3. It decrypts in memory without writing a copy of the input to scratch. Seeking can issue
new range requests elsewhere in the object. The S3 endpoint must honor byte ranges.
The worker closes the input when FFmpeg exits, even while it keeps segments for replay.
Compatible direct S3 playback still goes straight from the bucket to the client.

For encrypted S3 files larger than 2 MiB on disk, the web player reads ranges
as needed. Serve Prism over HTTPS or on localhost, allow the browser to load
`/prism-media-sw.js` from the site root and allow ranged `GET` requests from
Prism's origin in the bucket's CORS settings. The tab decrypts the data in
memory and renews expiring links without changing the player's position.
The `/prism-media/` address works only in that tab while the player is open.
Smaller files can play from an in-memory blob without a service worker.

During playback, a dropped connection, ten seconds without data, a
short read or HTTP 408, 500, 502, 503 or 504 can trigger one retry of
the same encrypted range. The browser checks ownership again and
verifies the replacement before use. It does not retry a corrupt chunk
or immediately repeat a request when storage specifies `Retry-After`.

If opening an encrypted object fails in Watch or Listen, Prism asks the
worker once to authorize the same file and position without direct decryption.
This also applies if the service worker can't start for a large file. The
worker rechecks access and bitrate limits. **Worker Direct Play** or **Worker
Stream** means the worker now reads and decrypts ranges, so media counts toward
its traffic. Check the bucket's CORS rules and public endpoint to restore direct
play. An HTTP denial the browser can read, a failed integrity check or closing
the player does not trigger this fallback.

The HLS session response reports `stream_start_ms` on the original file's timeline.
When copying video, FFmpeg can start at the keyframe **before** the requested position.
The same FFmpeg process writes the first packet's timing to `first-video.framecrc` in
session scratch. It isn't a playable asset. For a seek in the last second of a
video or audio file with a known duration, the worker starts at least a second
before the end (or at zero for a shorter clip), so FFmpeg has frames to encode.
The web player skips the difference. For a multi-file book, each part has its
own start and duration while the player shows progress through the whole book.
With hls.js it shows the selected file's full duration while conversion runs. A
seek before the first keyframe or past the generated segments stops that session
before starting a new one. You don't need a second conversion slot to seek.
Desktop mpv can also reopen a finished playlist when the requested frames
aren't in its local buffer. This is normal on slower connections. A complete
playlist tells the player how long the movie is, not which frames it has read.

**Stereo playback.** If dialogue is missing on stereo speakers, turn on **Settings →
General → Playback → Mix surround to stereo**. This tells the worker to mix the
selected soundtrack, not switch to a different one. Mixing uses one conversion slot
and sends the media through the worker, even for S3. Compatible video stays intact
when the bitrate limit allows it. The switch starts off. It affects new Watch and
Listen sessions on this device, not Cast receivers. Turn it off to allow direct
surround playback again.

Workers that support this option return `supports_audio_channel_limit: true` from
`GET /api/v1/info`. The switch sets `capabilities.max_audio_channels` to 2 on
playback requests. Clients can send 1 for mono or any whole number through 255
as a ceiling. Omit the field or send `null` for no channel limit. The worker checks
the selected track, or the file's channel count for audio without a track list.
When a track lacks a positive channel count, Prism uses its standard FFmpeg
layout, such as `5.1(side)`, if present. An unknown count and layout alone don't
force conversion. Encoded audio is stereo or mono.

**HDR playback.** If HDR looks washed out, try **Settings → Watch → Playback →
Convert HDR to SDR**. This asks the worker to convert HDR10 and HLG for new Watch
sessions on this device, including mpv. It uses one conversion slot and streams
through the worker, even for S3. It doesn't change SDR video, Listen or Cast.
Turn it off to allow direct HDR playback again. It's off by default.

The switch appears when `GET /api/v1/info` returns `supports_hdr_tone_mapping: true`.
It sends `capabilities.requires_sdr: true` even if the device accepts the video codec.
Omitting the field or sending `false` allows the worker to copy compatible HDR video.

**Transcoding settings.** From an administrator's main profile, open Admin → Server →
Playback → Transcoding. Changes apply to new streams and casts on this worker without
a restart. Lowering a limit doesn't interrupt conversions already running.

- Simultaneous conversions: 1 to 32, default 2. A remux, audio conversion or video encode
  uses one slot until FFmpeg finishes or stops. When all slots are busy the worker returns
  `429` rather than queuing another conversion. Retry after one finishes. Direct play and
  replaying completed segments don't need a slot.
- HLS segment length: 2 to 8 whole seconds, default 4. Shorter segments can reduce the
  wait for the first picture at the cost of more requests. When encoding video, the worker
  forces a keyframe near each boundary. Remuxing and audio conversion preserve the original
  video keyframes, so their segments can be longer.
- Idle timeout: 1 to 120 whole minutes, default 15. Each successful read of an HLS
  playlist, initialization file or segment restarts that session's timer. A player
  with enough buffered data can stop requesting files even while playing. The
  worker answers later requests with `410` and `transcode_expired`. The web and
  desktop players then open a new conversion at the same position when playback
  resumes. Increase the timeout to avoid that wait after long pauses. Shorten it
  to free disk space sooner. A stream stopped from the dashboard answers `404`
  and stays stopped.
- Replay cache: 1 to 1,048,576 MiB, default 4096 (4 GiB). The worker counts completed
  HLS playlists, initialization files and segments across all qualities. Over budget,
  it removes the least recently read replays first, but only after a minute without
  a successful read. This can end a paused or buffered session before its idle timeout.
  This is not a disk quota: running conversions and recently read files can use more
  space. The next conversion applies a changed budget to the whole replay cache.
- Output per conversion: leave blank for no limit, the default, or enter 1 to
  1,048,576 MiB. The worker measures HLS output across all qualities of a single
  conversion, including temporary segments. If the total exceeds the limit, Prism
  stops that conversion, removes its output and frees the slot. A long movie can
  stop mid-playback. Choose another version or raise the limit and retry.
  Direct play is unaffected. Leave extra disk space for writes between samples,
  simultaneous conversions and completed replays. This isn't a volume quota.
- H.264 encoder: **Automatic** (default) tries VideoToolbox on macOS and uses
  software elsewhere. To prefer a particular encoder, choose **Apple VideoToolbox**,
  **NVIDIA NVENC**, **Intel Quick Sync**, **VAAPI** or **AMD AMF**. Choose based
  on the worker's hardware, even if you watch on another device. The menu lists
  choices the worker understands, not installed GPUs. **Software only** starts
  with `libx264`. With a bitrate limit, Automatic on macOS and Apple VideoToolbox
  can still use hardware for adaptive H.264. Single-quality conversions and
  other H.264 encoders use software when capped.
  This setting doesn't change video copies, VP9 or audio conversions.

`GET /api/v1/admin/settings/transcode` returns the effective values and the
read-only `encoder_preferences` list. `PUT` takes both
`max_concurrent_transcodes` and `hls_segment_duration_secs` as integers, plus optional
`idle_timeout_minutes`, `temp_cache_max_mb` (MiB), `max_output_mib` (0 disables
the per-conversion limit) and `hw_accel_preference`
(`auto`, `software`, `prefer_videotoolbox`, `prefer_nvenc`, `prefer_qsv`,
`prefer_vaapi` or `prefer_amf`). Omitting an optional field or sending `null` keeps its
current value. On upgrade, an out-of-range cache size uses the default. An absent
encoder setting means Automatic. Unrecognized stored encoder names continue to
use software. New invalid values are rejected.
Reset defaults (`DELETE`) removes all six overrides from the worker database.
There are no environment overrides for these settings. Existing sessions keep the
timeout, output limit and encoder they started with, even after a reset.

For conversions the worker prefers H.264 and AAC. A client that lists VP9 but not H.264
gets VP9 video. A client that lists Opus but not AAC gets Opus audio. These alternatives
need FFmpeg with `libvpx-vp9` and `libopus`, respectively. If only the audio needs
conversion and the bitrate limit permits it, the worker copies the original video.

When the worker encodes video tagged HDR10 (PQ) or HLG, it converts the picture to
standard dynamic range (BT.709) for both HLS qualities. Look for **tone mapping**
in the playback reason. The color conversion runs on the CPU even when a hardware
encoder compresses the result. It needs FFmpeg's `lut3d` filter and about 843 KiB
of extra scratch space during encoding. Direct play, remux and audio-only conversion
preserve the original HDR picture. A 10-bit file without an HDR transfer tag does
not trigger tone mapping.

If the hardware encoder fails to start or produces no playable segment in 15 seconds,
the worker clears partial output and tries `libx264` once in the same slot. It also
does this when either opening VideoToolbox fragment exceeds the bitrate limit.
The worker checks both before giving the player a link.
The retry keeps the seek position and soundtrack. It does not replace an
already playing stream or retry a known storage or input failure. VP9 uses `libvpx-vp9`.

In Admin → Dashboard → Now playing, look below the device for the playback
reason. For video conversions this includes the encoder that produced the stream
and says **software fallback** with the name of the encoder that failed. An encoder listed
in server information describes the FFmpeg build, not a successful conversion.

When the worker needs to encode video, it offers two qualities if it knows both
codecs, the longer side is at least 854 pixels and the bitrate limit is at least
1 Mbps or unset. The player can switch at segment boundaries without losing the
selected soundtrack. The lower quality is at most 480 pixels on its longer side.
Both qualities use one conversion slot but take more CPU and disk than a single
encode. Look for **adaptive** in the playback reason. The dashboard shows the
higher target, not the quality the player is currently fetching. Smaller or
unprobed files, tighter limits, remuxes and audio conversions use one quality.

The HLS cap covers video, audio and fMP4 media overhead, not network headers, the playlist
or the initialization file. The worker reserves room for audio before assigning the video
rate. At low rates it scales down the picture and can use mono audio. The dashboard shows
encoder targets, not measured network speed. With copied video and converted audio the
combined target is unknown. For each quality the worker checks bytes against segment duration,
counting a final fragment under two seconds with its predecessor. If the result exceeds
the cap, the worker refuses the oversized segment. With one quality, it releases the
slot and reports the failure in **Now playing**. If the worker was copying video,
the Watch web player tries once more with video encoding under the current
limit. With two qualities the worker returns HTTP 409 for an oversized segment
so the player can switch to the other quality. If both published segments for
the same interval exceed the limit, the worker stops the job and reports the
limit in **Now playing**. Try another version or review the applicable limits.

The worker waits up to 15 seconds for a playable first segment. If FFmpeg then stops
adding segments for two minutes, the worker ends the job even if a player keeps polling.
For a failure after startup, check **Now playing** for the encoder and **Conversion
stopped** message. The worker releases the slot and removes the temporary files.
After correcting the problem, choose **Retry playback** in Watch. A normal stop or
idle timeout shows no failure message on the dashboard.

If you see **incomplete or damaged media input**, let the copy finish or restore the
source file, rescan the source and reopen the title. An MP4 can stop at a whole
frame without FFmpeg reporting an error. If the MP4 header declares more media
bytes than are available, the worker discards the conversion instead of saving
a shorter replay. This check doesn't detect every kind of damage.

If you see **incomplete HLS output**, check free space, disk quotas and file size limits
on the worker's transcode disk. A write can stop early even when FFmpeg reports success.
The worker checks the initialization file and media fragments before serving them and
discards the affected conversion. Fix the storage problem and reopen the title. You
don't need to restart the worker. Completed segments stay available for seeking
until the session stops, reaches its idle timeout or leaves the replay cache.
After expiry, reopen the title to start a fresh session. Stopping a session or shutting
down the worker releases the process and its temporary files, not the source media.

**HLS storage.** The worker writes temporary video and audio to `transcode` under
its data directory. To use another disk, set `PRISM_TRANSCODE_TEMP_DIR` when
launching the standalone or desktop worker. The standalone `--transcode-temp-dir`
option takes precedence. Use an absolute path to a private folder outside your
libraries. In Docker, mount the volume and use its path inside the container.
Restart the worker to change locations. Remove the option and variable to go back
to the default. Changing the path doesn't move files or clean the previous folder.

If the worker can't create a session there, direct play still works. The
conversion error tells you whether to check the path, grant the worker write
access or free space on the transcode disk. Check quotas and file size limits
if space appears available. Retry playback after the fix. Each new conversion
tries the same location again, even without a restart.

During a conversion you may see a second worker or desktop process alongside
FFmpeg. It stops FFmpeg if the worker crashes. It doesn't start another server
or open a window.

After a crash, reopen the title. On startup the worker removes abandoned HLS files
that it can identify as its own. It leaves live sessions, unmarked folders from
older versions and folders with unexpected files alone. Use a local filesystem
that supports file locks. If the worker can't mark or lock a session, playback
can continue but automatic crash cleanup isn't available for that session.

**FFmpeg and ffprobe.** The worker runs these as separate programs.
FFprobe reads video streams and chapters. FFmpeg generates previews,
analyzes media and converts playback. The HLS supervisor uses the same
locations as the worker.

- To choose a specific installation, set `PRISM_MEDIA_TOOLS_DIR` to the
  absolute directory containing both executables. Start the worker or
  desktop app with that environment. Prism uses only that directory for
  the two tools. Leave the variable empty or unset for automatic discovery.
- For a portable installation, put both tools in `prism-tools` beside the
  executable. For a macOS app built with its own tools, the next location
  is `Contents/Resources/prism-tools`. Otherwise the worker searches the
  absolute directories on its own `PATH`. A login item or service may
  inherit a different `PATH` from your terminal.
- Use trusted executables that the worker account can run. Keep the tool
  directory outside media, upload and scratch folders. Prism doesn't
  download tools or change your system `PATH`.

If a tool goes missing, restore it in the same directory. Retry playback
for FFmpeg. For missing stream details, check the worker log for
**Cannot start ffprobe**, then use **Admin → Libraries → Rescan everything**
after repair. The worker can still file movies by name while probing is
unavailable. Changing the environment requires restarting the worker.

`GET /api/v1/admin/system/hwaccel` reports the FFmpeg build's listed
encoders. Failure to start FFmpeg or read that list returns a conversion
error. Playback tries the requested operation independently.

**Resume on launch.** The apps keep what they showed and had open for each profile on each device:
the mode, section and pages, the audio bar's queue and spot, and the video or book in front. It
is saved in the browser or app and, every 15 s while it changes (and as the app closes), on the
worker (`PUT /api/v1/me/launch-state`, table `launch_states`, at most 64 KiB, newest wins by the
device's clock, never later than the worker's). `GET /api/v1/me/launch-state?device_id&platform`
gives this device's state, else the newest from the same kind of device, else the newest from any,
so a new install or a cleared browser opens where the profile last was. Each device can turn it off
in Settings > General > Startup ("Open where I left off").

## 14. First-run setup

The first time an admin signs in to a server with no libraries (on the main profile), the web app
shows setup instead of empty pages (`features/setup/`):

1. **Metadata.** What Prism looks up online and with what: shows, music, books, audiobooks and
   podcasts need no account; movies need a free TMDB key for posters, summaries and cast, and
   without one keep the title and year from their file names until a key is added and the library
   rescanned. The key is optional (Skip) and saved first, so the first scan already uses it.
2. **Your media.** A library's name and type, and its first storage: a folder on the server or an
   S3 bucket, the same fields as Admin > Libraries > Add storage. Adding it creates the library
   and starts the scan.
3. **First scan.** Files found, titles filed (albums, songs, shows, movies, books, audiobooks,
   podcasts) and how many need a look in Pending, with what the queue is doing now. It counts as
   done once nothing is left to do now; lookups waiting to retry a service that didn't answer
   don't hold it up, and are named. Prism carries on in the background either way.

"Open Prism" or "Set up later" puts setup away on that browser (`prism_setup_done:<server>` in
local storage). Another browser sees it again only while the server still has no libraries.

## 15. Tests

- `crates/prism-worker-lib/tests/activity_test.rs`, `collections_test.rs`,
  `users_test.rs` (admin actions, owner protection, member 403s, presence, activity) and
  `dashboard_test.rs` (bytes counted on stream, download and relay; a real transcode in now
  playing with its bitrate; summary buckets; stop).
- `crates/prism-worker-lib/tests/metrics_test.rs`: 404 while off, member 403s, 401 without
  or with a wrong token, the scrape parsed with `prometheus-parse` before and after a stream and
  a scan (the counters move), route templates (no ids in labels), scrape-time gauges, token
  rotation and turning off. `run_phase4_web_e2e.py` does the
  same from the Settings dialog.
- `crates/prism-cli/tests/roundtrip_test.rs`: back up a live worker holding an encrypted MinIO
  file, check the key and dump aren't readable in the file, verify, reject a wrong passphrase
  (library and binary), restore into a new folder, sign in and decrypt the file bit-exact, then
  export and import the key. Phase 7 also restores through the CLI into external PostgreSQL.
  `restore_failure_test.rs` checks rollback and retry after a rejected row on both database modes.
- `crates/prism-worker-lib/tests/comics_test.rs`: CBZ, RAR and zip-named-`.cbr` comics
  scanned, the manifest, ranged CBZ reads, worker pages byte-exact, the saved page; with
  `PRISM_TEST_MINIO_ENDPOINT` set, an encrypted CBR served by the worker and an encrypted CBZ
  handed out as direct S3. `run_phase4_web_e2e.py` reads them in the browser.
- `crates/prism-worker-lib/tests/device_auth_test.rs` (expiry, rate limit, slow-down, one-time
  approval by the right user, profile pinning), `offline_test.rs` (every rule kind, kids limits,
  the budget, reports), `cast_test.rs` (expiry, scope, revocation, sign-out, kids limits, token-scoped subtitles),
  `cast_receiver_test.rs` (the app ID setting, which links are direct, the presigned URL and key
  for encrypted MinIO files, revocation) and
  `car_test.rs` (every branch, ordering, downloads per device, kids limits, 404 and 401).
- `tests/e2e/run_phase4_acceptance.sh` runs the Phase 3 acceptance, then every Phase 4 check
  (Rust, Vitest, desktop, Android, iOS, tvOS and `run_phase4_web_e2e.py`), then the cleanup
  audit.
- E2E: `run_web_e2e.py` (import activity) and `run_phase3_web_e2e.py` (collections, movies,
  the user page, your own profile, the dashboard with a live stream).
- `crates/prism-worker-lib/tests/launch_and_renew_test.rs`: launch states per device and profile
  (newest wins, a clock ahead is capped, Kids profiles kept apart, bad input refused) and link
  renewal (worker streams and unknown sessions refused; an encrypted MinIO link renewed and read
  back; another user, another profile, a title the Kids profile may no longer play, and a signed-out
  session refused). `run_phase6_web_e2e.py` sections `resume_on_launch` and `link_renewal` do it in
  the browser.
- `crates/prism-worker-lib/tests/events_test.rs`: which sockets get which events (libraries,
  Kids limits, profiles, admins, playlists), a profile switch within 5 s and `4401` on sign-out.
  `profile_state_test.rs`: progress, ratings and preferences per profile, stale writes refused,
  a clock ahead clamped. `crates/prism-db/tests/profile_state_migration_test.rs`: rows from before
  0013 land on the main profile. `run_phase6_web_e2e.py` sections `live_sync`, `offline_replay`
  and `first_run_setup` do it in the browser.
- `tests/e2e/run_phase6_acceptance.sh` runs the Phase 5 acceptance (which runs Phases 1–4), then
  every Phase 6 check (clippy, the Phase 6 worker suites with Docker MinIO, the identification
  benchmark, Vitest, the web build and `run_phase6_web_e2e.py`), then the disk and cleanup audit.
