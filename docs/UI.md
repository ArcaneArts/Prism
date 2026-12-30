# Prism UI

The web app (`apps/web`) is also the desktop (Tauri) and mobile (Capacitor) UI. Shared building
blocks live in `packages/ui` and are imported from `@prism/ui`. Screens in `apps/web` compose them;
they shouldn't style their own dialogs, menus, selects or checkboxes.

## Layout rules

- Wide screens show the modes (Watch, Listen, Read, Settings, Admin) in a sidebar with the current
  mode's sections indented under it, and the header names the current page (`page-title`, lined
  up with the content). A mode's first section is its root: the mode's own row opens it, so it
  isn't listed under it. Phones keep the mode menu top-left and show every section, the root
  included, as a bottom tab bar.
- The Library picker appears only when at least two libraries have titles the current profile
  can see in the selected section or category. A library's configured types alone don't qualify it.
- Movies opens with sort and filter controls above the full movie grid. Watch Home keeps
  Continue watching, recent titles and collections.
- The account button is the sidebar footer: the active profile's avatar (initials on a color
  fixed per name, a baby for a kids profile), name and `@username` or profile kind. On phones
  it's just the avatar, top-right. Its menu leads with who's browsing, then "Switch to" (the
  other profiles; hidden when there are none), Profile, Playing on devices, Settings,
  Manage profiles (main profile only) and Sign out.
- On a phone with biometrics set up, the PIN dialog offers **Save PIN with
  biometrics on this device**. Anyone enrolled on the device can use that PIN.
  The worker checks it each time. You can still type the PIN or choose **Use
  account password**. Use **Forget saved PIN** to remove it, including when
  biometrics are unavailable. Switching servers or signing out clears saved PINs.
- Playing on devices shows this profile's live players, with the current sign-in first.
  Each row shows the device, title, state and position. A short suffix distinguishes
  duplicate names. On another device, use Play or Pause, drag or tap the timeline,
  or seek with the keyboard. Listen queues also offer Previous and Next. While a
  command is pending the controls wait for the device to confirm it. Check the
  playhead before retrying a timed-out command. A paused Listen queue also offers
  **Move here** when this device has no active queue. The destination stages the full
  queue, current track, exact position, repeat mode, playback rate and silence-skip
  preference, reports readiness while paused, and only then releases the source. A
  denied destination or a 15-second timeout before readiness leaves the source
  paused and clears the staged queue. The destination confirms the source has
  stopped with a fresh request, independent of any earlier list refresh. If final
  confirmation is lost, check both devices before retrying. The list refreshes
  every two seconds while open and faster while waiting. If the worker is
  unreachable, a retry button replaces the list.
- Settings: General (account, profiles, theme, stereo mix and "Open where I left off"), Offline
  (per-device auto-sync rules, space budget and planned files), Watch (skip intros and credits;
  the player engine in the desktop app), Listen (volume leveling), and Import (Pending above
  Upload; main profile only, so a kids or parental profile never sees it). A mode with no options
  has no page.
  Content comes in through sources and libraries; there's no separate Import mode.
- Admin: Dashboard, Server, Libraries and Users. Server → Playback shows the current
  conversion slots, HLS segment length, idle timeout, replay cache budget, output limit
  if set and H.264 encoder preference. Configure opens the `TranscodeSettings` dialog
  to change them or reset them to the worker defaults. Clear **Output per conversion**
  to remove the limit for new conversions.
  The H.264 menu lists the worker's accepted preferences, not the browser's hardware.
  Older workers show only the controls they support. Libraries is a grid of wide cards, one per
  library: its picture over a blur of itself in the library's color, its size, item count and
  pending count, what it holds by kind, and its storage with each location's size. A card opens
  the library's page, where its storage is added (a folder, or an S3 bucket with its credentials
  entered right there), scanned and removed; there's no separate Storage list. A failed listing
  shows **offline** and a recovery hint on that row. A successful scan clears the hint, even
  when started from the CLI. The library reports partial scans instead of claiming success.
  Storage no longer attached to a library appears under the grid. A user's row opens their page.
  When an upload blocks removal of storage or a user, the dialog names the file, uploader,
  destination and expiry. **Cancel upload…** asks for confirmation with **Keep upload** focused.
  Canceling the transfer closes the dialog. Removing the user or storage is a separate action.
- Library and user pages are detail pages: the window takes the chosen color, else the
  picture's, else the app's violet. Libraries and users each carry an optional picture and
  color, set in `AppearanceDialog` (`POST /api/v1/images` stores the picture). Your own picture,
  name and color are edited from Settings > General and show on the account button.
- Shows, movies, podcasts, albums, artists, genres and audiobooks open as **detail pages**, not
  dialogs (see "Detail pages" below). The sidebar stays visible beside them.
- Page actions go in the header, top-right, through `<PageActions>`. An action that needs input
  opens a `Dialog`. Don't put input forms inline in cards.
- No filler subtext. Labels name the thing; hints only when the field is easy to get wrong.
- Phone inputs stay at 16px so iOS doesn't zoom. Respect safe areas (`env(safe-area-inset-*)`).

## Accent colors

Each mode has one accent, set as `--accent` / `--accent-on` on `:root` by
`applyAccent(accentFor(mode))` in `apps/web/src/lib/navigation.ts`. Sections inside a mode
keep its color. Both are registered with `@property` as colors. A mode change snaps them under the
page's blur-in. On a detail page, `applyAccent` crossfades to the artwork's color over 450 ms, and
the audio bar crossfades to each song's color, both a frame at a time (`lib/accentFade.ts`). Never
give them a CSS transition: Chromium's renderer crashed when the window resized mid-transition (a
phone turning as a page opens or a song starts).

Focus rings use `--accent-ring` when a mode sets one, else the accent. Watch sets a neutral one
(the foreground at 55%), so a focused empty field doesn't read as an error in red.

| Mode | Accent |
| --- | --- |
| Watch | red `#e3242b` |
| Listen | Spotify green `#1ed760` |
| Read | blue `#3b82f6` |
| Settings, Admin | Prism violet `#8b5cf6` |

Use the theme names, never raw colors, for anything that should follow the accent:
`bg-primary`, `text-primary-foreground`, `ring-ring`, and the `tint-200` … `tint-950` scale
(color-mix of the accent toward the theme's ink: white on dark, near-black on light).

## Themes

Light, Dark or System, chosen in Settings → General and kept per device (`lib/theme.ts`,
localStorage `prism.theme`). System is the default and follows the device live. The choice is
applied as `data-theme` on `<html>`: by an inline script in `index.html` before the first paint
(no flash), then by `initTheme()`.

- `index.css` defines every color role once for dark (`@theme`) and again under
  `:root[data-theme="light"]`. Components use the roles, never raw grays: `background`,
  `foreground`, `card`, `muted`, `secondary`, `accent` (hover fills, a tab's pill, progress
  tracks), `border`, `surface` (tooltips, toasts), `popover` (menus, sheets), `control` (a
  switch's track) and `wash`, the ink of translucent hovers, rings and skeletons
  (`bg-wash/[0.04]`, `ring-wash/10`: white on dark, black on light). Status text is `danger`,
  `warn` and `ok` (pale on dark, deep on light), with `danger-box`, `danger-edge` and `warn-box`
  for the quiet boxes around them.
- Artwork stays as it is in both themes: posters and their placeholders, the dark gradient
  tiles of libraries and collections without a picture, video and the player. Text over art
  keeps its scrim; the scrims and the detail page's color mix from `--color-background`, so they
  turn light with the page.
- Avatars without a picture use `light-dark()` so their pastel or deep fill follows
  `color-scheme`.

## Components

| Component | Use it for |
| --- | --- |
| `Button`, `ActionButton`, `IconButton` | Actions. `ActionButton` collapses to an icon on phones; `IconButton` always has an `aria-label`. A disabled default button turns muted gray at full opacity rather than a faded accent. |
| `Dialog` | Any form or detail view over the page. A bottom flyout on phones (with a grabber; a swipe down closes it once its content is scrolled to the top, and it sits above the on-screen keyboard), a centered card on wider screens. No border: the panel's fill and the backdrop make the edge. Escape, X and the backdrop close it, the first field gets focus, `onSubmit` wraps the body in a form, `error` shows above the footer. Set `dismissible={false}` on long multi-field forms (Add storage, Add user, New profile, New playlist) so a stray tap or swipe can't throw the edits away; they still close from Cancel, X and Escape. |
| `Sheet` | Full-screen surfaces: the video player and the readers. |
| `Menu`, `MenuItem`, `MenuLabel`, `MenuSeparator` | Dropdowns. Portaled with fixed positioning so nothing clips them; arrow keys move between items. `selected` makes an item a checked radio item. |
| `Tabs`, `CountBadge` | Header section tabs with the sliding pill. |
| `Field`, `Input`, `Select`, `Segmented` | Form fields. `Select` keeps the native picker (better on phones); `compact` matches small toolbar buttons, and `quiet` drops its fill (like an outline button) where it sits on a tinted surface such as Now Playing. |
| `Checkbox`, `Switch` | Booleans. `Switch` for settings that apply right away, `Checkbox` for choices inside a form or list. Both render a real checkbox, and `data-testid` lands on the input. |
| `List`, `ListRow`, `ListAvatarButton`, `SectionHeader`, `Toolbar` | Any row-based view: pending files, tracks, playlists, settings and admin lists. Flat tiles, see [Lists](#lists). |
| `PosterCard`, `Rail`, `MediaGrid`, `ArtPlaceholder` | Artwork-first media. `PosterCard` keeps its title on the art over a blur tinted from the artwork, details on hover, and lifts with an artwork-colored outline and play button; `shape="circle"` for artists, an array of `art` for a 2×2 playlist mosaic. See [CARD_TEXT.md](CARD_TEXT.md). `ArtPlaceholder` gives missing art a stable per-title gradient. |
| `ArtworkImage` | Use for worker artwork. On a linked relay the image and `useArtworkAccent` share one authenticated download. The last viewer releases the temporary URL or cancels the request. Direct images keep their original source. |
| `EmptyState`, `Skeleton`, `ProgressBar` | Empty, loading and progress states. |
| `Scrubber` | Every player's seek bar: the audio bar's top edge (`line`), Now Playing (`sheet`), and the HTML5 video and mpv players (`overlay`). Drag with a mouse, finger or pen, with a time bubble (a trickplay frame on video) that seeks once on release; a tap jumps; a mouse hover previews. Arrows move 5 s (30 s with Shift), Page Up/Down a tenth, Home/End the ends. Chapter and marker ticks. Its hit area is taller than the line, more so on phones, with `touch-action: none`. Its math is in `lib/scrub.ts`. |
| `BarBlur`, `ProgressiveBlur` | Edge blur: a blur whose radius thins out at an edge. `BarBlur` is a blurred bar's material. See [EDGE_BLUR.md](EDGE_BLUR.md). |
| `Toaster`, `toast`, `errorText` | Transient feedback. Put `errorText(err)` in a dialog's `error` when the user can fix it, and in a toast otherwise. |
| `PageActionsSlot`, `PageActions` | Header actions, portaled into the app header. |

Hooks in `@prism/ui`: `useEscape`, `useOutsidePointer`, `useScrollLock` (ref-counted, so stacked
dialogs are fine), `useReducedMotion`, `useLatest`, `useScrolled` (true once the window has
scrolled; used to show a bar's scroll-edge effect only while content is under it),
`useKeyboardInset` (how much of the screen the on-screen keyboard covers) and `useSwipeToClose`
(the flyout's drag-down gesture).

Screens that most visits never open load on first use: `lazyNamed` (`apps/web/src/lib/lazy.ts`)
wraps the video player, the book readers, Admin and the TV layout in `React.lazy`, and hls.js is
imported only for a transcode. Render them inside a `Suspense`. Keep anything that the first
screen needs out of those chunks.

## Feature folders

Each mode's screens live in `apps/web/src/features/<mode>/`, split into small components (aim for
under ~300 lines a file). A folder's `index.ts` is its public surface; `App.tsx` and other
features import from there, not from the files inside.

| Folder | What's in it |
| --- | --- |
| `features/watch/` | `WatchTab` still lives in `components/WatchTab.tsx`; the folder holds `shelves.tsx` (shared rails), `AllTitles` (the Shows and Podcasts grids), `movies/MoviesView` (sort and filter controls above a grid that loads more as you scroll) and `collections/` (`CollectionsView`, `CollectionCard` with the collage, `CollectionPage`, `NewCollectionDialog`, `AddToCollection`, `look.tsx`) |
| `features/listen/` | `ListenTab` (shell: Browse, Playlists, Queue; Stats opens from Browse's header), `browse/` (`BrowseView`, `BrowseTiles`), `MusicSection` (Browse's overview and `TrackList`), `MusicShelves` (recent playlists, artists), `LibrarySections` (continue listening for audiobooks and podcasts, audiobooks, podcasts, queue), `AudioCard`, `StatsView`, `audio.ts` (queue item, cover and play-all helpers) |
| `features/detail/` | `DetailPage` (picks the page for a stack entry; `TitlePage` climbs from an episode or track to its show or album), `DetailHero` (`DetailFrame`, the two hero forms), `VideoPages` (`MoviePage`, `ShowPage`, `PodcastPage`), `useShow` (a show's seasons and next episode), `MusicPages` (`AlbumPage`, `ArtistPage`, `GenrePage`, `AudiobookPage`), `parts.tsx` (play pill, episode rows, track rows, facts) |
| `features/listen/playlists/` | `PlaylistsView`, `PlaylistDetail`, `CreatePlaylistDialog` (with the smart preview), `SharePlaylistDialog`, `DeletePlaylistDialog`, `SmartRuleBuilder`, `AddToPlaylistButton`, `usePlaylistActions` |
| `features/listen/player/` | `MiniPlayer` (mounted once in App), `usePlayerEngine` (the `<audio>` element: session, decrypt, normalization, seeks, sleep timer, progress sync, AirPlay, Now Playing), `MiniBar`, `Transport`, `NowPlayingSheet`, `PlaybackSettings`, `ChapterList`, `LyricsPanel`, `AudioBookmarks` |
| `features/read/` | `ReadTab` (shell), `LibrarySection` (formats, shelves, grids), `ProgressSection`, `BookCard`, `ShelfDialogs` (new, delete), `ReadingGoals` (card and add-goal dialog), `SeriesProgressCard`, `read.ts` |
| `features/read/readers/` | `BookReader` (picks EPUB, PDF or comic), `ReaderChrome` (bar, footer, notes panel placement), `AnnotationsPanel`, `SelectionToolbar`; `epub/` (`EpubReader`, `useEpubBook`, `useEpubSelection`, `ChapterArticle`, `EpubPanels`: contents, search, appearance); `pdf/` (`PdfReader`, `usePdfDocument`, `usePdfSelection`, `PdfPageView`, `pdfjs.ts`); `comic/` (`ComicReader`, `useComic`, `comicViews`) |
| `features/import/` | `pending/` (`PendingSection`, `PendingRow`: the parsed guess, the top suggestion as a one-click accept), `upload/` (`UploadQueueProvider` keeps the current profile's files across navigation, `UploadSection` and `UploadRow` show retry and cancellation, `uploadFile` sends parts and confirms the same session, `nativeUploads` hands files to the phone app and follows them, `reconnect` decides what retries by itself and when, `filePool` lends a slot on while a file waits for the user), `identify/` (`IdentifyDialog`, prefilled from the parsed title and artist or author; `SuggestionList`, `CandidateList`, `kinds.ts`), `CoverThumb` |

| `features/admin/` | `AdminTab` (shell: header actions and which dialog is open), `shared.tsx` (`useSubmit`, `DialogFooter`, `RowAction`, `RemoveDialog`, content types); `settings/` (`IntegrationsList` with `TmdbDialog`, `RelayDialog`, `MetricsDialog` (turns `/metrics` on, shows the scrape token once and a sample `prometheus.yml`) and `CastReceiverDialog` (the receiver URL to register and the Cast app ID), `FeatureSettings` with the online-matching, AcoustID, keyframe, intro, loudness and collection switches and `AcoustIdDialog`, `DesktopWorkerCard`); `libraries/` (`LibrariesGrid`, `LibraryCard`, `LibraryPage` with Add storage, Scan, Rescan all (with progress), Edit and Remove, `LibraryDialog` (name and type, then opens the page), `ReidentifyDialog`, `look.ts`: kind names, item counts, the library's color); `storage/` (`StorageList`: a library's storage with each location's files and size, the "Download cloud files" switch, how often it is scanned, the S3 CORS test, and Remove, which only takes shared storage out of this library; `AddStorageDialog`, and `storageForm.tsx`: `StorageFields`, `useStorageDraft` and `addStorage`, shared with first-run setup); `users/` (`UsersList` with presence, `UserPage`, `UserAccess`: role, status, limits and per-library access; `UserDialog`); `dashboard/` (`DashboardView`, `ColumnChart` and `ShareBar`) |
| `components/AppearanceDialog.tsx` | Name, picture (upload, remove) and color (swatches, a picker, or Auto) for a library, a user, or your own account |
| `features/account/` | `MyProfilePage` (the account menu's Profile), and the parts the admin user page shares: `DevicesSection`, `ActivitySection` (stats and history), `PasswordDialog` (change or reset), `Presence` (dot and label), `format.ts` |
| `features/offline/` | `OfflineSection` (Settings → Offline: per-device rules, space used, planned and skipped files, `Sync now` on desktop and mobile), `OfflineDialogs` (add/edit rule, edit device name and GB budget, remove device), `Downloads` (the titles on this device: under Settings → Offline, and instead of the page when the worker is away), `offline.ts` (`useSyncNow`, `useBackgroundSync` for the phone's native sync) |
| `features/cast/` | `CastButtons` and `CastActiveBar` (in `VideoPlayerModal` and `NowPlayingSheet`), `useAirPlay` (WebKit or iOS route picker, the receiver's name, signed-URL swap and swap back; `airplay.ts` holds the parts without React), `useVideoMediaSession` (the video player on the Media Session), `useCasting` (Chromecast session on Prism's receiver or the Default Media Receiver, receiver status, subtitle tracks, progress sync and disconnect cleanup), `castSdk.ts`, `castTracks.ts` (text tracks and receiver messages) |
| `castReceiver/` | `main.ts` starts the receiver. `receiver.ts` handles CAF playback, stop and retry. `resolve.ts` selects a source and enforces expiry. `lib/browserMedia.ts` decrypts ranges in the tab for the scoped `public/cast-receiver/sw.js`, which imports `public/prism-media-sw.js`. |
| `features/tv/` | `TvApp` and `TvAuthScreen` (10-foot layout for `?tv=1` and Android TV Leanback), `LinkDeviceDialog` (Settings → General and `?link_code=` QR deep link), `spatialNav.ts` and `useSpatialNav.ts` (2D D-pad focus), `tvMode.ts` |
| `features/search/` | `SearchDialog` (global search across Watch, Listen and Read, opened from the header button or `⌘K` / `/`, with scope tabs, `ArrowUp`/`ArrowDown`/`Enter` keyboard navigation and quick-play buttons). The worker matches titles, artists, album artists, authors, narrators and shows, and orders the results. Case, accents and curly quotes don't matter. The exact title comes first, then titles that start with the query, then people, then the rest. The section with the best match is on top. |
| `features/settings/` | `SettingsTab` (General, Offline, Watch: skip intros and credits, streaming quality and HDR to SDR on this device, and the player engine in the desktop app; Listen: volume leveling by track, by album or off, and streaming quality on this device; and Import: the live activity from `features/import/activity/`, then `PendingSection` and `UploadSection`) |
| `features/setup/` | `FirstRunSetup` (an optional TMDB key, a library with its first storage, the first scan's counts and activity) and `useFirstRunSetup` (shown to an admin on the main profile while the server has no libraries, until finished or put off on that browser). See [SERVER_ADMIN.md §14](./SERVER_ADMIN.md#14-first-run-setup). |
| `features/profiles/` | `ProfileSwitcher` (the account button and menu, with this device's logins on other servers), `LeaveServerDialog` (a phone keeps downloads from one server at a time), `PlayersDialog` (live players), `ProfileAvatar` (initials or a baby, `profileKind`), `UnlockDialog` (profile PIN or account password, with password required to leave a restricted profile for the main one), `ManageProfilesDialog`, `NewProfileDialog`, `shared.ts` (ratings, bitrate caps) |
| `features/auth/` | `AuthScreen` (sign-in and first-run setup over `AmbientWaves`), `ServerField`, `AuthForm` |

Shared pieces stay outside the features: `components/` (navigation, `LibraryFilter`, `MorePages`,
the video player, skip markers, the watch-party panel) and `lib/` (queries, stores, annotations, reading
sessions).
Listen's audio bookmarks reuse Read's `AnnotationsPanel`, the one cross-feature import.

### Detail pages (`features/detail/`)

- A card tap pushes a page onto `lib/detailStore.ts` (`openTitle`, `openArtist`, `openGenre`).
  The page takes the whole content column and blurs in forward (see "Page transitions"). The
  section underneath stays mounted but hidden, so Back finds it as it was, scrolled where it was.
- Back: the header's back button (`detail-back`, named after where it goes), Escape, or the
  mouse's back button. Any sidebar, tab or mode click clears the stack, including a click on the
  section already showing; that is how you get back to a section's root.
- Watch home's **Up next** has one episode per show: the first unfinished one after the last you
  finished, with the most recently watched show first. An episode you have started is under
  **Continue watching** instead. Specials never come next, missing files are skipped, and a
  finished show leaves the row. Cards in both rows have the show as their title and the episode in
  the detail line (`S1 E3 · Pilot`).
- A show's page opens on the season of its next episode, and the main button plays that episode
  (`next_episode` on `GET /api/v1/items/{id}`; `useShow` also serves TV mode). If the episode you
  played last is unfinished, the button resumes it. Opened from an episode's card, the page shows
  that season and plays that episode until you finish it.
- An episode, season or track opens its show or album page (`TitlePage` climbs the parents).
  Podcast episodes aren't filed under a show item, so a podcast episode (a Watch card, a Listen
  row) opens a page that gathers its show's episodes by show name
  (`GET /api/v1/podcasts/episodes?show=…`, audio and video, newest first).
- Cards that open a page keep a play bubble that plays on its own (`PosterCard` `onPlay`):
  movies, episodes, albums and audiobooks play or resume from the bubble. Shows have no bubble.
- The page is colored by its artwork: `useArtworkAccent` on the backdrop or cover becomes the
  app accent while the page shows (play button, sidebar highlight, tints). The whole window takes
  `--detail-bg` (the accent mixed into the background; `html.prism-detail` in index.css): page,
  sidebar and the window edge, with no seam (the page scrollbar floats over it). The hero art runs under the sidebar
  (`--sidebar-w`), and sidebar fills are translucent so they sit on the color.
- The header, the phone tab bar and the now-playing bar (collapsed or expanded) only blur over a
  detail page, with no tint, at rest and scrolled: the background already matches the artwork and
  the theme.
- `DetailHero` has two forms. With a wide still (movies, shows): the still is full-bleed behind
  the header, and a `ProgressiveBlur` with the accent tint tapers in from the text side (left on
  wide screens, bottom on phones). Without one (albums, artists, podcasts, genres, audiobooks): the
  cover sits sharp over a wide blur of itself.
- The still fades in only once it has loaded and fits (`heroArt.ts` `backdropFits`): at least 1.2
  times wider than tall, and at least 1280 px wide or 40% of the window's width, whichever is less.
  A portrait, small or broken still gives the cover form instead, so a poster is never stretched
  across a wide hero.
- Detail pages show a title's Extras (featurettes, trailers, deleted scenes) and, for a show,
  Missing episodes per season (aired, not in the library; hideable). Edit details and Fix match are
  in the title's `…` menu.
- Hero text: kicker (kind), title (`h1`, `detail-title`), byline, facts joined with dots, the
  play pill plus round icon buttons (shuffle, start over), the overview (tap to expand) and
  credits when the catalog had them. Below: episodes as rows (still, words, progress; the words
  tell episodes apart, so they are rows, not cards), tracklists, album rails and a Details list.

### Listen behavior

- Listen has **Browse**, **Playlists** and **Queue**. Browse keeps its tabs in one
  horizontally scrollable row. **Overview** shows recent albums, up to eight recent audiobooks,
  up to three recent podcast episodes, recent playlists, artists and recent songs. It skips empty
  sections. Choose Artists, Genres, Albums, Songs, Podcasts or Audiobooks for the full list
  (`GET /api/v1/listen/artists`, `/listen/genres`, `/listen/items?kind=…&genre=…`).
  Select the same category again to return to Overview.
  Left and Right switch tabs. Home and End jump to the first and last tabs.
- Full lists (Movies, Shows, Podcasts, Browse's categories, Read's library) load a page at a time.
  Put `<MorePages list={query} />` as the last child of the grid or list. It fetches the next page
  1500 px ahead and offers **Try again** when one fails. Home shelves stay short. **Play all**, or a
  song's play button, starts the loaded songs at once and queues up to 1,000 after them.
- Genres come from the file's genre tag at ingest and from the catalog on a match (Deezer's album
  genres, iTunes's primary genre), split on `;`, `/`, `,` and `|`.

- Music skips completion percentages in search and progress bars on covers. Return via the
  **Recent playlists** shelf at the top of Music (played or changed most recently; playing a
  playlist moves it to the front). Audiobooks and podcasts each show up
  to 20 unfinished titles for the active profile and library. Playing songs or episodes
  cannot push a book off its **Continue listening** shelf.
- A song always starts from 0:00 when it becomes current (next, previous, picking it). Audiobooks
  and episodes resume from their saved position, and remember their own playback speed and
  `Skip silence` toggle (`GET / PUT /api/v1/items/{id}/prefs`) independently per book or episode.
- The worker decides when a title is finished (`finished_at` in `routes/catalog.rs`). An audiobook
  or podcast episode is finished with a minute left, or 5 % of an episode shorter than 20 minutes.
  The time left is that of the whole book, so the end of one part or chapter doesn't finish it.
  Films and episodes are finished at 92 % and songs at 95 %.
- A finished title starts from 0:00 wherever Play is pressed (`resumeAtMs` in `lib/resume.ts`).
  Stop it partway and it can be resumed again. A book or episode that ends the queue goes back to
  0:00 and waits there.
- Opening a video pauses local audio. Closing the video leaves the queue paused at the same
  spot. Press **Play** to resume. **Audio only** instead puts the video in the audio bar at
  its current position. A song sent to a separate WebKit AirPlay receiver keeps playing.
- **Settings → General → Playback → Mix surround to stereo** applies to new Watch and Listen
  sessions on this device. It's off by default. Older workers that don't support the setting
  don't show it. Changing it doesn't interrupt the current song or change Cast playback.
- When the worker converts audio, the web player keeps the full track or book timeline. Seeking
  into another part of a book preserves speed and pause state. If the stream stops or access
  changes, the mini-player shows the error. Press **Play** to retry at the same position or
  **Next** to move on.
- The app opens where it was left, per profile and device (`lib/launchState.ts`, see
  [SERVER_ADMIN.md §13](./SERVER_ADMIN.md#13-playback-links-and-resume-on-launch)): the mode,
  section and open pages, the audio bar's queue, spot, speed, shuffle and repeat, and the video or
  book in front. Audio or video that was playing comes back paused 5 s earlier; paused, it comes
  back where it was. Nothing starts by itself. Settings > General > Startup turns it off per
  device.
- In Now Playing, bookmark the current time in an audiobook or podcast and
  add a note even if the connection drops. The time counts from the start
  of the whole book. Selecting a bookmark while paused keeps playback paused,
  including when the chapter is in a different file.
- Now Playing: on phones (below 640 px) it takes the whole screen, over the page, the audio bar and
  the tab bar, with a chevron at the top to close it (`now-playing-collapse`). Wider screens open
  it above the bar.

### PDF, EPUB and comic readers

- Shelves and their names are private to each profile. Counts include only
  books still visible to that reader. Removing library access hides a book
  from its shelf and restoring access brings it back in the same position.
- **Read → Progress** counts only volumes the profile can open. Next shows
  the first unfinished one in series order, keeping its original number.
  Selecting Next opens the reader or resumes the audiobook in the bottom
  player. The headphones icon marks an audio series. Next fetches the
  volume when selected, including books outside the latest 100 on Read
  home. A failed lookup leaves the button focused for keyboard retry.
- Notes, highlights and bookmarks sync across devices on the same profile.
  If the connection drops while reading, you can still add, edit and delete
  them. **Saved on this device** means Prism will retry for the same profile.
  The open title's Markdown download includes those changes. **Read → Progress
  → Export notes** includes only notes already synced to the worker.
- If another reader changes the same note, your draft stays on the device.
  Download Markdown to keep a copy. **Use synced version** asks before
  discarding your local change and checks the worker first. If the worker
  denies access to the title, the panel hides notes and disables export.
- Deleting a profile permanently removes its annotations on the worker.
  The confirmation focuses Cancel and keeps the dialog open if the request fails.

- In a PDF, open **Page size** between the zoom buttons to fit the width,
  fit the whole page or return to 100%. Both fit modes follow the space left
  beside Notes. Phones start at Fit width. Wider windows start at 125%.
  Two pages switches to one when the window narrows and returns when it widens.
- Select the page count at the bottom to enter a page number, follow a section
  in **Outline** or browse six thumbnails at a time in **Pages**. PDFs without
  an outline open directly to the thumbnails. A broken section leaves the
  dialog open so you can choose another. External links are omitted.
- Returning to a PDF restores the page and the vertical position on it, including after
  zooming or resizing. Earlier versions saved only the page, so those positions start at
  the top. Turning a page also starts at the top. Selecting a highlight in Notes moves
  to its text, even on the same page. On phones the notes panel closes to show the page.
- If a PDF cannot load or storage stops responding, **Retry** requests fresh access
  and reopens the current page. Closing the reader cancels pending direct S3 reads.
  The browser requests PDF structure and page data by range. PDFs with page descriptions
  scattered throughout the file can still need every range.
- The EPUB reader (`features/read/readers/epub/`) renders as one continuous surface across the top
  bar, Contents sidebar, reading viewport and footer, with `BarBlur` progressive edge blur tapering
  over scrolled text at both edges. Archive-relative images (`<img>`, SVG `<image>`, CSS `url(...)`)
  are inlined from the EPUB zip, EPUB 2 `toc.ncx` and `#fragment` anchors highlight and scroll to a
  single active section, and corrupt or DRM-encrypted archives show an explicit format error.
  On phones, Contents and Search open over a scrim. A tap on it closes them.
- For fixed-layout EPUB pages, Paginated fits the whole page and Scroll fits
  its width. The page keeps its own colors, type, artwork and text positions.
  Fonts and text size in Appearance apply to reflowable chapters, including
  those in a mixed book. Each fixed page uses a separate document with
  scripts and network loads blocked. Highlights scale with the page.
  A page without usable dimensions falls back to the regular reader.
- EPUB progress follows the first visible line below the toolbar. Another
  device uses the text location to reopen at that passage even when line
  wrapping changes. If there is no text there, Prism saves the relative
  offset within the chapter. Older chapter-only positions open at the top.
  Resizing and reopening a saved book leave its sync timestamp alone.
- Read's library has a Comics filter (shown once there's a comic). Comic covers are the first
  page, with the format badge (CBZ, CBR, CB7) like other books.
- The reader uses the shared `ReaderBar` and `ReaderFooter`: zoom, fit, two pages (wide screens
  only), right to left, close. Pages sit on the muted reader background with no frame.
- Fit follows the window (width when it's taller than wide, height otherwise) until the reader
  picks one. Zoom goes from 100% to 400% in quarter steps.
- Two pages: the cover and double pages (ComicInfo `DoublePage`, or an image wider than tall)
  stand alone; the rest pair up. Right to left puts the later page on the left.
- Turning pages: the footer buttons, arrow keys (left goes forward in right to left), Page
  Up/Down, Space, Home and End, a horizontal swipe, or a tap on the outer thirds. Swipes and
  taps pause while zoomed so they don't fight panning.
- The next two views and the previous one load ahead. The bar's badge says where pages come
  from: Worker Stream, Direct S3 or Direct Encrypted S3 (ranged zip), or Worker Pages for CBR
  and CB7. When reading the copy on this device, the badge says **Downloaded ZIP**.

### Offline rules

- `lib/downloads.ts` keeps the details of downloaded titles in IndexedDB. Players and readers open titles
  through its `openSession`, `itemDetail` and `comicManifest`, which ask the worker and use the copy on
  the device when it doesn't answer. `lib/connection.ts` says whether it is away.
- A downloaded CBR or CB7 contains the pages as a ZIP. The space budget uses the size
  of that ZIP. The reader keeps the original page order, reading direction, cover and
  last page, even if the worker reconnects while the comic is opening.
- Settings → Offline lists the account's registered offline devices (or just the active
  sub-profile's devices). Each device has a space budget (optional GB cap) and ordered rules:
  next episodes of shows in progress (or one show), audiobooks in progress, latest podcast
  episodes, a playlist, or a bookshelf. The bookshelf option appears only
  when the device is registered to the active profile.
- The page shows synced files and bytes alongside the worker's evaluated plan
  (`GET /api/v1/offline/plan`). Skipped titles over budget or missing a file
  appear by name. Titles blocked by profile limits appear as a single count.
  Main can preview another profile's device and edit its rules. To use
  **Sync now** or change background sync on this device, switch to the
  profile that registered it. Desktop and mobile apps save decrypted copies
  locally and report what they hold. Browsers can only manage rules.
- On a phone, this device also gets a "Background sync" list: "Sync with the app closed", and,
  once it's on, "Only on Wi-Fi" and "Only while charging". These are flat rows with trailing
  switches, like the rules. The first row's second line shows the last run or why it waits.
  "Sync now" on a phone runs the same native sync (`platform.offlineSync`).

### Casting

- Both `VideoPlayerModal` and `NowPlayingSheet` show `Cast` (Google Cast Web Sender SDK) and
  `AirPlay` wherever a picker exists: WebKit's on the media element (Safari and the macOS Tauri
  app with `allowsAirPlayForMediaPlayback`) or the iOS app's system route picker. While audio
  plays on an AirPlay receiver, the button is highlighted and its label is the receiver's name
  (iOS reports it, including a route picked in Control Center).
- Listen's AirPlay belongs to the player engine, not the sheet: collapsing Now Playing keeps it,
  and the next track in the queue moves to the receiver too. Switching sources preserves speed
  and position. If you disconnect, change tracks or close the player while the worker is still
  creating a link, Prism revokes the late link without changing the new playback source.
- Disconnecting before AirPlay loads keeps the previous position, speed and play state. If
  this browser can't decode the original video, **Play through worker** uses the receiver's
  last position, speed and pause state. Disconnecting alone doesn't start a conversion.
- Listen sends Now Playing details to the browser and native apps. Desktop media keys
  follow the foreground player, including HTML video and mpv. Stop pauses a video in
  place. Next and Previous leave the paused music queue alone until you close Watch.
  In Listen, Stop clears Now Playing. While watching, the audio bar doesn't accept
  keyboard focus or appear as a second player in the device picker.
- The phone lock screen follows the foreground player too. Video gets timed skips
  instead of track changes. Watch Together sends these controls to the room, so
  only the host can change playback until they open the controls to guests.
  Disconnecting clears the room's controls. Closing Watch returns to Listen paused.
- The next song, audiobook part or episode goes to the TV as well (`onEnded` in `useCasting`), and
  the session closes after the last one. Meanwhile the mini player's controls work the TV and show
  its position.
- While casting to Chromecast, `CastActiveBar` replaces the local video stage (or sits in the
  expanded audio sheet) with the receiver name, play/pause, scrub slider, 5 s progress heartbeats
  to the worker, and `Stop`. Disconnecting revokes the signed worker cast link and hands the
  playback position back to the local player. Local playback continues while the link is being
  created. If the receiver rejects the load or disconnects during it, Prism resumes the local
  player only if it was playing. Closing the player cancels setup and revokes even a late link.
- `Cast` launches the receiver app ID from `GET /api/v1/cast/config`: Prism's receiver when an
  admin set one, else Google's Default Media Receiver. With Prism's receiver, `CastActiveBar` shows
  a line under the title with what the TV is doing ("Decrypting on the TV, straight from
  storage", "Streaming through your Prism server" plus the reason it fell back, or the playback
  error in the danger color). The receiver sends it over the `urn:x-cast:art.arcane.prism`
  namespace.
- When the item has sidecar subtitles or text tracks inside its file, they go to the receiver as
  WebVTT text tracks (a forced track, else the default one, starts on; a forced track inside the
  file also needs the default flag), and `CastActiveBar` has a subtitle select.
- The receiver page (`apps/web/cast-receiver/`, `src/castReceiver/`) is Google's
  `cast-media-player` with a status pill in the lower left. It has no other UI; the TV remote and
  the sender control it.

### Video tracks

- The HTML5 player header shows **Version** for multiple copies and **Audio track** for
  multiple soundtracks on the active copy. The track label includes available language,
  title, codec and channels. Track numbers distinguish otherwise identical choices.
- Choosing a tagged soundtrack on a TV episode saves that language for your
  profile and series across devices. Up Next and version changes match by
  language, even if track numbers change. If several tracks match, Watch
  prefers the default, then the first match. If none match, the episode plays
  its own default and keeps your preference for later episodes.
- Choosing a subtitle language or **Off** also applies to later episodes
  for this profile. Watch prefers full subtitles over forced-only tracks
  in the same language. If no track matches, that episode uses its own
  default. Turning subtitles off overrides defaults until you select a
  language again. Desktop mpv also matches embedded tracks on direct play.
- When a saved soundtrack is an alternate track and mpv can play the
  original file within your limits, it selects that track before starting
  playback. This keeps embedded subtitles available. If mpv cannot select
  the track, Watch retries in the browser with the same soundtrack.
- Changing audio keeps the version, position, speed and pause state. Other videos
  use the new file's default audio on version changes. Choose tracks before casting or joining a room.
  For direct playback, mpv has its own track controls. During conversion, use
  **Audio track** in the header to change the soundtrack, just as in HTML5.
- Choose subtitles in the browser's video controls: SRT and WebVTT files next to
  the video, and text tracks inside it. On the same
  version, changing audio, seeking into a new conversion or retrying playback
  keeps the selected track or **Off**. Cues follow the movie clock even
  when the playlist starts at an earlier keyframe. A subtitle file wins over a
  track inside the video when both match the saved language.
- The worker may read the whole video to get a track out of it. After three
  seconds a notice says so, and the captions appear when they are ready. If the
  track is damaged, a short message says it could not load and the video plays on.
- When WebKit plays an MP4 directly it lists the file's own text tracks. Watch
  uses those instead of adding them a second time.
- At the end of a video, mpv holds the last frame. **Play** starts again from
  the beginning. To replay just a scene, seek to it first, then press **Play**.
- If the browser recognizes a video but fails to decode it during direct play,
  Watch tries conversion once. For direct S3 outside Watch Together, choose
  **Play through worker** to allow conversion. Changing the soundtrack keeps
  conversion on for that version.
- If a copied video segment exceeds the bitrate limit, Watch tries once with
  video conversion in hls.js and native browser HLS. It keeps the position, soundtrack,
  captions, speed and pause state. A second refusal offers **Retry playback**.
- Native HLS uses the available video area and preserves the aspect ratio.
  Switching to a lower quality leaves the player size unchanged, so WebKit
  can return to the higher resolution when bandwidth recovers.
- During adaptive playback, hls.js switches quality if a segment exceeds the
  bitrate limit. If neither quality fits, Watch shows the limit and offers
  **Retry playback** instead of repeatedly requesting the same segment.
- After a stream stops, **Retry playback** opens the same version and soundtrack at
  the last playable position, keeping the speed and pause state. The header still
  shows how the worker delivered the video. Casting and Watch together return when
  the player opens a new session.

### Desktop player engine

- Settings → Watch → Player engine (desktop app only) switches `VideoPlayerModal` between the
  `<video>` element and mpv. mpv draws in a native view under the webview, so while it plays the
  player sheet uses `tone="clear"`, `html.prism-native-video` clears the page behind it, and
  `MpvStage` floats a blurred control bar (play/pause, time, seek, audio, subtitles, speed,
  volume) over the picture.
- On macOS, libmpv's software renderer draws into a view beneath the controls.
  Resizing fits the picture without stretching it. Closing the player removes
  that view. A library without the required render API falls back to HTML5.
- When the worker converts a video, the time and scrubber refer to the whole file.
  Seeking outside mpv's buffered ranges opens a new conversion at the chosen
  position, even when the worker has finished the whole file. It keeps the
  speed and soundtrack and leaves a paused video paused. If the conversion starts
  at an earlier keyframe, mpv reads ahead to the requested frame, even when
  changing soundtracks near the end of a short video.
- Sidecar `.srt` / `.vtt` / `.ass` files reach mpv as subtitle tracks (`mpv_load`'s `subtitles`),
  named like the HTML5 `<track>` labels ("English", "French (Forced)"). The `<video>` element gets
  only SRT and WebVTT. Watch fetches the selected text track with account
  and, when linked, relay headers. The browser gets a temporary WebVTT URL
  that expires when the player closes or reloads. If the download fails,
  switch subtitles off and select the track again to retry in place.
  On a linked relay, mpv gets a private subtitle link for this playback.
  The worker converts SRT to WebVTT and leaves ASS styling intact.
  In mpv, changing the soundtrack or seeking into a new
  conversion keeps the chosen sidecar or **Subtitles off**. Cues follow the movie
  clock even if the worker starts at an earlier keyframe.
  If mpv can't read a subtitle, a small dismissible notice sits above the control
  bar with mpv's message, and playback goes on.
- If libmpv won't load or direct playback fails, Watch switches to HTML5 once.
  `MpvFallbackNotice` shows the original error and can be dismissed. The switch
  keeps the version, last position, speed, pause state, SRT or WebVTT selection
  and selected soundtrack when mpv reports its file stream index. If a running conversion fails, use
  **Retry playback** to request a new session with HTML5.
- When an item has trickplay sprites (`trickplay_vtt_artifact_id`), both the HTML5 player
  (`TrickplayScrubBar`) and `MpvStage` display cropped `160×90` sprite frames and timestamps above
  the timeline while hovering or dragging. For local video the worker spreads up to 25 frames
  across the full runtime. Both timelines use the shared `Scrubber`. The player
  fetches both artifacts with the viewer's credentials, uses a temporary object URL for the
  image and releases it on close or profile change. A missing preview doesn't stop playback.
- During conversion, the Prism scrubber above the browser controls covers the full file,
  even without preview images. With hls.js, the browser controls also show the full runtime.
  Native HLS controls can show only the converted portion or a live stream. Use the Prism
  scrubber to jump anywhere. Seeking outside the available segments opens a new stream at
  the requested time, keeping the version, soundtrack, speed and pause state. Further
  scrubber input while it loads replaces the pending target.
- Both players offer **Skip Recap**, **Skip Intro**, **Skip Credits** and **Skip Preview**
  above the controls. The buttons follow edits made during playback. Settings → Watch
  can skip intros and credits automatically once per play. Rewind to watch a skipped
  section without turning off the setting. Watch Together and Chromecast follow the
  room or receiver clock instead.
- Watch Together pauses if the connection drops or the worker goes silent for 12 seconds.
  While **Reconnecting**, the player hides the invite, members, chat and room controls.
  It rejoins at the room's current position, even if someone paused or skipped ahead
  while you were offline. If the room closed or your profile lost access, the player
  stays paused and explains why it stopped trying. Switching profiles in another tab
  that shares this login closes the old player and reloads that tab for the new profile.
  A separate login keeps its own profile.
- **Leave party** and **End for everyone** wait for the worker to confirm the change.
  If the request fails and the room is still live, retry without losing your chat
  draft or leaving playback. After confirmation, the video stays paused with solo
  controls. **Audio only** and automatic skips are unavailable in the room.
- Browser and desktop media keys follow the same rules as the room buttons. Play, pause, stop
  (pause) and seek affect everyone. Only the host can use them unless the host opens
  controls to guests. They do nothing while connecting, reconnecting or in a closed room.
- When an episode ends or reaches a `credits` marker (outside Watch Party and Cast), `UpNextOverlay`
  floats a 10-second countdown card for the next episode in the season (or episode 1 of the next
  season) with `Play now` and `Cancel`.

### Car (Android Auto and CarPlay)

- The car screens are native templates, not the web UI. Both platforms show the worker's
  `/api/v1/car/browse` tree as six tabs or folders (Recent, Playlists, Albums, Audiobooks,
  Podcasts, Downloads), with artwork and listening progress on each row. Picking a row plays its
  album, playlist or show from that row, resuming where the profile left off, then opens the
  system Now Playing screen.
- With the app running, the queue plays in its web player. With the app closed, it plays
  natively in the car service (ExoPlayer on Android, AVPlayer on iOS). CarPlay's Now Playing then
  has an Up Next button listing the queue; picking an entry plays it. An item that won't start
  shows the worker's error in an alert (CarPlay) or the player error (Android Auto).
- Head units fetch artwork with the token in the query string. Signed out, the lists say "Open
  Prism on your phone and sign in." (Android Auto) or "Open Prism on your iPhone and sign in."
  (CarPlay).

### TV mode and device linking

- `?tv=1` (and the Android TV Leanback build via `PrismAndroidTV` / `window.__PRISM_TV__`) mounts
  `TvApp` instead of the sidebar/tab shell. Everything works with D-pad arrow keys, `Enter` and
  `Escape`/`Backspace`: `TvAuthScreen` displays an 8-character code and QR SVG while polling
  `/api/v1/auth/device/token`; `TvApp` shows large type, scaled focus rings, always-visible card
  subtitles (no hover reliance), TV detail pages, and `VideoPlayerModal` with auto-focused
  `Skip Intro`. A page covers the grid it was opened from, and Back returns to the same card.
  Episodes end in the same Up Next countdown as the web player, with **Play now** focused. TV's
  **Continue watching** row also holds the Up next episodes.
- Signed-in devices approve TV codes in `LinkDeviceDialog`, opened from Settings → General → Link
  a TV or device or directly from the QR code's `?link_code=XXXX-XXXX` URL, with an optional
  profile picker so a TV can be linked straight onto a Kids profile.

### Import activity, collections, people and the dashboard

How these work on the server is in [`SERVER_ADMIN.md`](./SERVER_ADMIN.md).

- In **Settings → Import → Upload**, choose a writable library and source.
  **Add folder** keeps the selected folder and subfolders in each path, so
  two files with the same name stay separate. It skips names starting with a
  dot, including entire dot directories. **Add files** still picks individual
  files. You can also drop files and folders together on the Upload section.
  If the browser cannot read a folder, the rest of that drop stays out of
  the queue so you can retry it as a whole.
  Review the paths before starting the upload. Unidentified items stay
  behind until you choose a match or select **Upload anyway**.
  A lost connection shows **Waiting for connection** and continues by itself. Only a
  refusal shows **Retry**.
- **Import activity** (Settings → Import, and compact on a library page): a summary line
  (running, queued, waiting, failed), then flat rows. Running rows spin with their step and a
  progress line; queued rows say "Queued"; waiting rows say what they wait on; finished rows get
  a check and fade out; failed rows show the error and Retry. Rows keep their height as they
  change state. With nothing running, one calm line instead of an empty box.
- **Collections** (Watch → Collections, and a rail on Watch Home): artwork-first cards with
  the name and count below (`CARD_TEXT.md`). The cover is a collage drawn on the client from the
  first four posters, a chosen picture, or the collection's color. The collection page uses
  `DetailFrame` and `DetailHero` in the collection's color. Arrange mode drags on desktop and has
  up and down buttons for touch and the keyboard.
- **Users list:** avatar with a presence dot, the name, a role badge only for owner and admin,
  Disabled when it applies, and `@username · status` ("Watching Echo", "Active now", "Seen 3h
  ago").
- **User page** (Admin → Users → a person) and **your profile** (account menu → Profile) share
  sections from `features/account/`: Access (role, enabled, bitrate, rating) and Libraries on the
  admin page only, then Devices, Profiles and Activity. Switches save at once and roll back on an
  error. Your own page hides devices and password on a sub-profile.
- **Dashboard** (Admin → Dashboard, the first Admin section):
  - Now playing first (refetched every 5 s), then the range picker (24h, 7d, 30d, remembered
    per viewer), stat tiles, the two charts, usage by library and person, top titles, recent
    plays and health.
  - A Now playing row shows delivery and bitrate below the device. When a session is
    available, its playback reason wraps below that, including the video encoder and
    any startup fallback. A heartbeat alone doesn't identify the encoder. A failed
    conversion keeps that context and shows the failure below it for up to two
    minutes. Count failures separately and don't offer Stop on a failed row.
  - Charts are inline SVG (`ColumnChart`): one axis, stacked columns at most 24 px wide with 4 px
    rounded tops and a 2 px gap between stacked parts, hairline gridlines, a tooltip on hover or
    keyboard focus, a legend when there are two series, and a screen-reader table. Colors come
    from `--viz-1`, `--viz-2` and `--viz-grid` in `index.css`, checked for color-vision
    deficiency and contrast against each theme's background (the light theme's steps are under
    `:root[data-theme="light"]`).
  - Shares are flat rows with a thin bar under the label (`ShareBar`), not pie charts.

## Data layer

All TanStack Query keys and domain hooks live in `apps/web/src/lib/queries.ts`.

- **Login lifetime:** `lib/sessionView` gives each sign-in its own query cache and app tree.
  Signing out or changing workers clears private queries, details, playback and browser media
  controls. A token refresh keeps the view. Capture `prismClient.profileSignal` before an async
  restore and ignore the result if the profile changed while it was loading.
- **Query keys:** Never write raw string-array `queryKey: ["..."]` literals in feature or component
  files. Import `queryKeys` or a domain hook (`useLibraries`, `useWatchHome`, `useListenHome`,
  `useReadHome`, `useSources`, `useUsers`, etc.) from `lib/queries`.
  - Grep invariant: `grep -rn 'queryKey: \[' apps/web/src/components apps/web/src/features` returns no matches.
- **Mutations & async actions:** Use `useAppMutation` (for TanStack mutations) or `runAction` (for
  async click/submit handlers). Both guarantee errors are surfaced via `toast(errorText(err), "error")`
  or routed into a dialog's inline `error` state (`onError` / `setError`) — never silently dropped.

## Lists

Rows are flat list tiles, like Material's: no card per row, no border around the list, no
divider lines. Rows are separated by their own padding (at least 56px tall) and a 2px gap. Use
`List` + `ListRow` for every list of rows; don't build rows out of `Card`s or `divide-y`.

- **Leading:** `icon={Cloud}` puts the icon in a 40px round avatar tinted with the mode accent.
  `leading` takes anything else (artwork, or a `ListAvatarButton` for the row's main action, e.g.
  play).
- **Text:** `title` (14px medium) and `detail` (12px muted, one line, truncates).
- **Trailing:** badges and buttons on the right. When the row is too narrow (text would drop under
  14rem), they wrap below the text, still right-aligned.
- **States:** a row with `onClick` becomes a keyboard button (Enter/Space) with a subtle hover
  layer (white 4%); `active` tints it with the accent. Rows without `onClick` have no hover.
- **Alignment:** `List` pulls its rows out by 0.75rem (`-mx-3`), so row text lines up with the
  page's content edge and the hover layer has room on both sides.
- Cards stay for things that are cards: artwork (`PosterCard`) and grouped forms or summaries.

When to use tiles versus content cards, full anatomy, and examples:
[docs/LIST_TILES.md](LIST_TILES.md).

## Scrollbars

Default, everywhere: a thin rounded thumb with no visible track, like the overlay scrollbars on
phones. A scrollbar shows where you are and lets you drag; it isn't part of the layout's visual
design, so it shouldn't draw a lane down the side of the window. Defined once, app-wide, in
`packages/ui/src/styles.css`. Don't style scrollbars per component.

| Setting | Value |
| --- | --- |
| Gutter (`--scrollbar-size`) | 9px, transparent (WebKit/Chromium reserve it); none for the page (`PageScrollbar`) |
| Inset (`--scrollbar-inset`) | 2px transparent border, so the visible thumb is 5px |
| Thumb | white 20%, hover 35%, dragging 50%, fully rounded, at least 32px long |
| Track, corner, arrow buttons | none |
| Applies to | `@media (pointer: fine)` only (mouse/trackpad) |

- **Touch devices keep their native indicators.** Phones and tablets already draw thin overlay
  indicators that take no space and fade when idle, which is the target look. Styling them would
  only make them worse.
- **Engines.** Chromium and WebKit (Safari, the macOS desktop app's WKWebView) get the
  `::-webkit-scrollbar` rules, which allow exact sizes. Firefox only supports `scrollbar-width: thin`
  plus `scrollbar-color`, applied under `@supports not selector(::-webkit-scrollbar)`. Chromium
  would let those standard properties override the `::-webkit-scrollbar` rules, so they must not
  reach it.
- **`color-scheme`** follows the theme (`dark` on `:root`, `light` under `data-theme="light"`).
  Without it WebKit drew its light default scrollbar (the grey gutter) on a dark page, and native
  pickers and autofill rendered in the wrong theme. The thumb is `--color-wash` at 20–50%.
- **Hiding a scrollbar** (horizontal rails): `[scrollbar-width:none] [&::-webkit-scrollbar]:hidden`
  on that element, as `Rail` does. Only hide one when the content also scrolls another obvious
  way (swipe, arrow buttons).
- **The page's scrollbar floats** (`PageScrollbar` in `@prism/ui`, mounted once in App). CSS
  can't make a styled desktop scrollbar float over content, and the canvas color in an empty
  gutter can't match a page whose art runs to the edge (a detail page's hero). So on
  mouse/trackpad devices the page's native scrollbar is hidden (`html.prism-page-scrollbar` in
  styles.css) and `PageScrollbar` draws the same thumb, fixed at the window's right edge over
  the content: a 12px hit area, the 5px thumb 2px from the edge, dragged or clicked beside to
  jump. Scrolling itself stays native. It sits over the header (z-30), under the mini player and
  overlays, ends above the bottom bars, and hides while an overlay locks the page.
- **Nested scroll areas keep the native gutter.** They sit on flat surfaces, where an empty
  transparent gutter is invisible.
  Don't fake overlay scrollbars with JavaScript.

## Motion

`packages/ui/src/styles.css` defines the entrance animations: `prism-fade-in` (backdrops),
`prism-rise-in` (dialogs, toasts), `prism-pop-in` (menus), `prism-stagger` (children of a
grid fade in one after another), and the page transitions below. `prefers-reduced-motion` turns
all of them off.

### Page transitions (`lib/pageTransition.ts`)

Opening a detail page, going back, and changing section or mode all run through
`pageTransition(motion, update)`. The new content blurs and fades in with an exponential ease-out
(`prism-page-in-*`, 320 ms), nudged from the side it comes from: from the right going forward, from
the left going back, from below for a new section (which opens scrolled to its top). The old
content blurs and fades away over it (`prism-page-out-*`, 220 ms): a static copy of `<main>` laid
over itself under the header, sidebar and bars, in a closed shadow root so tests and assistive tech
never see it, then removed. The header, sidebar and bars don't animate. Entrances fill `backwards`
only, so no filter or transform lingers on the content.

Keeping a switch smooth with a big library:

- **Only the screenful is copied.** The outgoing copy takes what is on screen; anything off screen
  becomes an empty box of the same size, and nothing inside the copy replays its entrance.
- **Long lists mount in batches** (`useProgressiveCount` / `Progressive` in `@prism/ui`). `Rail`
  renders 8 cards in the first frame, `MediaGrid` 18, `List` 24, and the rest follow a batch per
  frame. Only the first batch fades up with `.prism-stagger`. Home pages mount their shelves
  the same way (Watch: three, then one a frame). Nothing renders a whole library in the frame it appears in.
- **The data is already there.** Once the app is idle it prefetches the Watch, Listen and Read
  home pages into the query cache (`prefetchMediaHomes`), so a first switch renders shelves at
  once instead of loading them in.
- **Live updates patch the cache.** `lib/serverEvents.ts` writes a progress event into every
  cached query that holds the item and refetches only that tab's home, and only when the item
  joins or leaves a progress shelf. Scan and identification bursts refetch at most once a second.
  Players and readers write progress through `lib/progressSync.ts`, which queues it while offline
  and replays it on start, on reconnect and when the browser comes back online.
- **The accent snaps on a mode switch.** `--accent` is an inherited registered property: animating
  it on `:root` restyles every element each frame, which stalled switches for half a second. It
  crossfades only on detail pages (`html.prism-detail`), where the artwork's color arrives late.
- **Tabs aren't kept mounted.** Revealing a hidden, fully mounted tab (`<Activity>`) measured
  slower than a fresh batched render from the cache: every card is restyled at once.

Effects are welcome here; this is a media app. Keep them away from places where they cost
something: readers keep effects off, and the video player pauses them while playing.

### Edge blur (`BarBlur`, `ProgressiveBlur`)

Blurred surfaces taper off at their edges: the blur radius thins out instead of a full blur
fading in opacity. Every blurred bar uses `BarBlur`; any other blur that meets sharp content
(text over full-bleed card art, for example) uses `ProgressiveBlur`. The defaults are locked in
`EDGE_BLUR` / `BAR_TINT`. How it works, when to use it, and the values:
[docs/EDGE_BLUR.md](EDGE_BLUR.md).

While something plays on a phone, the mini player's blur runs on under the tab bar
(`BarBlur` `extend`), and the tab bar draws none of its own, so the two read as one blurred
surface collapsed and expanded. The tab bar sits above that blur (z-41) so its icons stay sharp;
on wide screens the sidebar does the same (z-41) except while the player is expanded over it.
The seek line has no track: a rounded accent line with a soft blurred glow.

On wide screens the sidebar is transparent and sits above the header (z-40), and the header's
`BarBlur` runs on under it (`md:-left-[var(--sidebar-w)]`). Content scrolling under the header
blurs across the full window width, so there is no seam where the sidebar meets the header.

### React Bits Starter effects (`apps/web/src/effects/`)

Four `@reactbits-starter` (`-tw`) components are installed into `apps/web/src/components/react-bits/`
and exposed through accent-aware, reduced-motion-aware, lazy wrappers in `apps/web/src/effects/`:

| Component | Wrapper | Where used | Why |
| --- | --- | --- | --- |
| `silk-waves-tw` | `AmbientWaves` (lazy WebGL chunk + CSS glow fallback) | Watch hero ambient layer (lands with the Cycle 5 Watch folder); sign-in and first-run screen (`features/auth`, turned 90° on phones so the light reaches a tall screen) | Gives a cinema-like moving light field derived from the active mode's `--accent`; unmounts automatically while any player/reader is open or under `prefers-reduced-motion`. |
| `depth-card-tw` | `TiltFeatureCard` (0 extra deps) | Not used yet (meant for a featured card) | Subtle 3D perspective tilt on pointer hover; disabled automatically on mobile/touch and reduced motion. |
| `staggered-text-tw` | `HeroTitleReveal` (lazy `motion` chunk) | Watch hero title (lands with the Cycle 5 Watch folder) | Clean word-stagger headline reveal when featured media changes. |
| `luminous-type-tw` | `LuminousHeading` (0 extra deps) | Not used yet (meant for a display heading) | Drifting accent-tinted spotlight shimmer without adding any runtime dependency. |

`<EffectsProvider paused={Boolean(activePlayback || activeBook)} accentHex={...}>` in `App.tsx`
is the single switch that pauses/unmounts ambient effects during playback, Watch Party, or reading.

Listen and Read use no effects on purpose: their screens are lists, covers and widgets, and the
readers must stay effect-free. Stat numbers and shelf names are also asserted as plain text by the
E2E suites, which a split-letter text effect would break.

## Tests

`packages/ui` has Vitest + Testing Library tests under `src/__tests__` (jsdom). The Playwright
suites in `tests/e2e` drive the app by `data-testid`. When you change an ID or a flow, update those
suites in the same change.

## Screenshots

`python3 scripts/ui-shots.py OUT_DIR` starts a scratch worker with a mock TMDB, seeds a library,
and screenshots every mode, section and dialog at phone (390×844) and desktop (1280×800) sizes.
It needs a built worker (`cargo build -p prism-worker`), ffmpeg, and Playwright for Python. Use `--only phone` or
`--only desktop` to halve the run.
