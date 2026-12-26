# List tiles and content cards

How Prism shows a collection of things: flat list tiles for rows, content cards for artwork.
Read this before building any list, grid or rail.

Code: `packages/ui/src/components/list.tsx` (`List`, `ListRow`, `ListAvatarButton`) and
`packages/ui/src/components/media.tsx` (`PosterCard`, `Rail`, `MediaGrid`, `ArtPlaceholder`), all
exported from `@prism/ui`. Tests: `packages/ui/src/__tests__/list.test.tsx` and `media.test.tsx`.
Reference uses: `features/import/pending/PendingRow.tsx` (tiles with actions), `features/listen/MusicSection.tsx`
(album cards above track tiles), `features/listen/playlists/PlaylistDetail.tsx` (tiles with a play
button and reorder/remove actions).

## The rule

- **Content is text: list tiles.** Files, tracks, episodes, chapters, playlists, sources,
  libraries, users, settings. Use `List` + `ListRow`.
- **Content is artwork: content cards.** Movies, shows, albums, audiobooks, books, collections,
  anything with a poster or cover. Use `PosterCard` in a `Rail` or `MediaGrid`.
- **`Card` is a surface, not a row.** A `Card` groups one form, summary or settings block. Never use
  it once per item in a list, and never stack a column of cards that each hold one row.
- **No dividers, no list borders.** Rows are separated by spacing alone. Don't use `divide-y`, a
  bordered box around the rows, or a `Card` around the list.

## Choosing

Ask what the person scans to find the thing.

| They scan by | Use | Example |
| --- | --- | --- |
| Name, path, status, numbers | List tiles | Pending files, a tracklist, admin sources |
| Cover or poster | Content cards | Movies, albums, books |
| Both, on one screen | Cards for the browsable set, tiles for the detail | Music: albums as a card rail, tracks as tiles below |
| Artwork exists but is small or secondary | A tile with art as `leading` | Upload queue (a 40×56 poster thumbnail per file) |
| A form or a summary | A `Card` (or a `Dialog`) | Upload destination, reading goals, feature settings |

Signals that you want tiles, not cards:
- Each item has a few words, maybe a path or a count, and some actions.
- People act on many items in a row (identify, scan, reorder, remove).
- The list can be long; tiles fit 8 to 12 per screen, cards 2 to 4 rows.

Signals that you want cards:
- The item has artwork, and the art is how people recognize it.
- The main action is "open" or "play", not several management buttons.
- Browsing and discovery matter more than density.

If an item has no art yet but normally would (a movie before metadata arrives), still use a card:
`PosterCard` falls back to `ArtPlaceholder`, a stable gradient per title. Don't switch an
artwork set to tiles because some covers are missing.

## How a list tile looks

A tile is a row with no background of its own. It only gets a background when hovered (if it's
clickable) or when it's the active item.

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ (◉)  mystery_clip_01.mp4                    video  uncategorized  ▶ Play  ✦ Identify │
│      Unsorted/mystery_clip_01.mp4 · 27.7 KB                                  │
└──────────────────────────────────────────────────────────────────────────────┘
  ↑ leading      ↑ title / detail                         ↑ trailing
```

(The box only marks the row's bounds; nothing is drawn there.)

| Part | Value |
| --- | --- |
| Row | `min-h-14` (56px), `px-3 py-2`, `rounded-lg`, `gap-x-3` |
| Gap between rows | `gap-0.5` (2px) |
| Row background | none |
| Hover (clickable rows only) | white 4%; keyboard focus 6%; pressed 7% |
| Active row | accent tint `bg-tint-950/40` (hover 50%), title in `text-tint-200` |
| Leading avatar (`icon`) | 40px circle, `bg-tint-950`, icon `text-tint-300` at 18px |
| Title | 14px medium; wraps badges inline after the name |
| Detail | 12px `text-muted-foreground`, one line, truncates |
| Trailing | right-aligned, `gap-1.5`, small buttons (`size="sm"`) and badges |
| List heading (`title`) | 12px uppercase, muted, tracking-wide |
| Horizontal alignment | `List` is `-mx-3`, so the row text lines up with the page edge and the hover layer extends 12px past it on both sides |

The avatar and `ListAvatarButton` take the mode accent, so the same list is violet in Import,
green in Listen and so on (see the accent table in `docs/UI.md`). Never hard-code a color.

### Dense tiles

Inside a dialog listing many short items (album tracks, audiobook chapters), make the row shorter
and the title regular weight, with the number muted in front:

```tsx
<ListRow
  className="min-h-11"
  onClick={() => play(idx)}
  title={
    <span className="truncate font-normal">
      <span className="mr-2 tabular-nums text-muted-foreground">{idx + 1}</span>
      {track.title}
    </span>
  }
  trailing={<span className="text-xs text-muted-foreground tabular-nums">{duration}</span>}
/>
```

## How a list tile works

- **Clickable rows.** Give `ListRow` an `onClick` and it becomes `role="button"` with
  `tabIndex=0`. Enter and Space activate it, and it gets the hover layer. Rows without `onClick` are
  plain and have no hover, because a highlight that leads nowhere is a lie.
- **Trailing controls are separate.** Clicks inside `trailing` don't reach the row's `onClick`,
  and key presses on a trailing button don't trigger the row. A row can open on click and still have
  its own Identify, Remove or Scan buttons.
- **Wrapping.** The leading and text block has a 14rem minimum (`flex-[1_1_14rem]`). When the
  trailing controls don't fit beside it, they wrap to a second line, right-aligned. A wide screen
  gets one line; a phone gets the name and path in full with the actions underneath. Short trailing
  content (a duration plus two icon buttons) stays on the same line. Don't fight this with
  `hidden sm:flex` on actions; let it wrap.
- **The main action as the avatar.** When a row has one primary action (play), use
  `ListAvatarButton` as `leading` instead of a separate button. It is the same 40px tinted circle,
  brighter on hover, with a focus ring and an `aria-label`.
- **Pass-through attributes.** `data-testid`, `data-position` and other attributes land on the row
  element. Put row IDs on `ListRow`, not on a wrapper.

## How to render a list

```tsx
import { List, ListRow, ListAvatarButton, Badge, Button, EmptyState } from "@prism/ui";
```

**Rows with an icon and actions** (Pending):

```tsx
{items.length === 0 ? (
  <EmptyState icon={Inbox} title="Nothing pending" />
) : (
  <List>
    {items.map((obj) => (
      <ListRow
        key={obj.id}
        icon={obj.kind === "audio" ? FileAudio : FileVideo}
        title={<span className="truncate">{obj.filename}</span>}
        detail={`${obj.relative_path} · ${size}`}
        data-testid={`pending-row-${obj.filename}`}
        trailing={
          <>
            <Badge variant="outline">{obj.kind}</Badge>
            <Button size="sm" onClick={() => identify(obj)}>Identify</Button>
          </>
        }
      />
    ))}
  </List>
)}
```

**A titled group** (Admin): `<List title="Sources">…</List>`. The title is the section label;
don't add another heading above it.

**Clickable rows that open something** (Playlists):

```tsx
<ListRow
  icon={p.kind === "smart" ? Sparkles : ListMusic}
  onClick={() => open(p.id)}
  title={<span className="truncate">{p.name}</span>}
  detail={`${p.item_count} items · ${duration}`}
/>
```

**Rows with a play action** (tracks, podcasts, playlist entries):

```tsx
<ListRow
  leading={<ListAvatarButton icon={Play} label={`Play ${t.title}`} onClick={() => play(idx)} />}
  title={<span className="truncate">{t.title}</span>}
  detail={t.artist}
  trailing={<AddToPlaylistButton item={t} />}
/>
```

**The current item** (queue): `active={idx === currentIndex}`.

**Small art** (upload queue): pass the image as `leading`, 40×56 and `rounded-md`, with a tinted
`bg-tint-950` box as the fallback. Keep it at the avatar's width so text lines up across rows.

**A checklist in a dialog** (pick sources, pick movies): wrap the `Checkbox` rows in
`<div className="-mx-3 space-y-0.5">` and give each `rounded-lg px-3 py-2 hover:bg-white/[0.04]`,
or put them in `List`. Same spacing, same hover, no borders.

**Empty state:** `EmptyState` (icon plus a short title), not an empty bordered card with grey text.

## Content cards

A content card is the artwork. `PosterCard` puts its text on the art (`text="overlay"`, the
default) or below it (`text="below"`). Which one, what is always visible, and what waits for hover:
[docs/CARD_TEXT.md](CARD_TEXT.md). The values below describe the overlay.

With the overlay, the art is the whole card. The title and the play progress sit on the bottom of
the art, over an edge-blur scrim. The year and rating unfold under the title on hover. There is no
text below the card and no box.

| Part | Value |
| --- | --- |
| Art | `rounded-xl`, `ring-1 ring-white/5`, `shadow-lg shadow-black/40`, `object-cover` |
| Shapes | `poster` (2:3; movies, shows, books), `square` (albums, podcasts), `wide` (16:9; episodes, video podcasts) |
| Scrim | `ProgressiveBlur` up from the bottom edge: full blur behind the text, then a 3rem taper back to sharp art. `CARD_BLUR_LAYERS` (5) layers, tint `CARD_SCRIM` (the app background at 45%, so it dims the art in the dark theme and would lighten it in a light one). |
| At rest | Title only (14px medium, one line, truncates), plus the progress bar when there is one. As short as possible. |
| Progress | 4px bar under the title, accent fill on a 20% foreground track, shown while 0 < progress < 1. A finished title passes 0 (`resumeShare`) |
| On hover or keyboard focus | Card lifts 4px, art zooms 5%, accent glow and ring, play bubble rises in the middle. The details row (`subtitle` left, `meta` right, 12px at 75%) unfolds under the title. |
| Unfold motion | The row's height animates (`grid-template-rows` 0fr → 1fr, 300ms, `cubic-bezier(0.2, 0.9, 0.3, 1)`), so the title, progress bar and scrim rise to make room instead of jumping. The text inside slides up 6px and fades in 75ms behind. On leave it folds back with no delay. |
| Touch screens | `@media (hover: none)`: details are always shown, since there is no hover. |
| Reduced motion | No transitions; the row opens and closes instantly. |
| Text color | `--color-foreground` (75% for details) with a soft background-colored text shadow; all theme variables, so a light theme flips it. |
| Overlays | `badge` top-left (format), `corner` top-right (a menu button, outside the main button) |
| Missing art | `ArtPlaceholder`, a gradient seeded by the title plus an optional icon; the title sits on it the same way |

Overlay grids use the same gap both ways (`gap-3`, `md:gap-4`), since there is no text row under the
cards. `<MediaGrid text="below">` adds vertical room for cards with text below.

Why it's built this way:
- **Height, not a crossfade.** Fading the details in place leaves the title sitting still and a gap
  appearing. Animating the grid row from 0fr to 1fr changes the real layout height, so everything
  above it, including the blur behind it, moves with it. The overlay is bottom-anchored, so it grows
  upwards.
- **One scrim, not a gradient.** The blur makes text readable on any poster, busy or flat, without
  a flat black band. See `docs/EDGE_BLUR.md`.
- **Blur cost.** 120 cards scrolled in headless Chromium at 16.7ms per frame, the same as with the
  blur turned off. Cards use 5 layers instead of the bar's 8.

Lay cards out in one of two containers:
- **`Rail`**: a titled, horizontally scrolling row with arrow buttons on pointer devices. Use it
  on home screens and anywhere a section is one of several ("Continue watching", "Albums").
  `itemClassName` sets card width (default `w-32 sm:w-40`).
- **`MediaGrid`**: a responsive grid when the section is the whole page (all movies, a library).
  Columns come from `shape`: poster 3/4/5/6, square 2/3/4/5, wide 1/2/3.

Add `prism-stagger` to the grid for the staggered entrance. Use `TiltFeatureCard` only for one or
two featured items, not a whole grid.

Any other text over full-bleed art (a hero, a featured card) uses the same kind of
`ProgressiveBlur` scrim, not a flat dark gradient. See `docs/EDGE_BLUR.md`.

## `Card`, the surface

`Card` (`rounded-xl border bg-card`) is for one block of related content that isn't a list:
- a form section (upload destination),
- a summary or widget (reading goals, series progress, listening stats),
- an alert-style notice.

It can contain a `List`; the list stays flat inside it. Don't put one `Card` per row, and don't
use `Card` with `divide-y` as a list container. That is the pattern this doc replaces.

## Don't

- Don't use `Card` per row, `divide-y` or a bordered box around rows.
- Don't hand-roll row markup (`flex items-center justify-between px-4 py-3 …`) for a list. Use
  `ListRow`, so spacing, hover, wrapping and keyboard behavior stay identical everywhere.
- Don't show artwork-first content (movies, albums, books) as tiles to save space. Use cards.
- Don't put management actions (identify, reorder, delete) on content cards. Put them in a menu
  in `corner`, or in the detail dialog the card opens, which can use tiles.
- Don't add a hover highlight to rows that do nothing when clicked.
- Don't hard-code colors in avatars or highlights; they follow the mode accent.

## Where Prism is today

| Screen | Tiles | Cards |
| --- | --- | --- |
| Import: pending, upload queue | Pending files show the parsed guess (title · artist or author) and the top suggestion as a one-click accept, with play and identify actions; queued uploads with identify/remove. Cover or poster thumbnail as `leading` | — (the upload destination is a form `Card`) |
| Identify dialog | Suggestions and search results, cover beside the text | — |
| Listen: music | Tracks (`track-row-*`), with play, add-to-queue and add-to-playlist | Albums (`AudioCard`, text below) |
| Listen: audiobooks, podcasts | Podcast episodes; the album and audiobook dialogs list tracks and chapters | Audiobooks and continue listening (text below) |
| Listen: queue, playlists, stats | Queue entries, playlists, playlist entries, collaborators, smart preview, top artists/tracks, history | Stats numbers and ranked lists sit in `Card` surfaces |
| Listen: now playing | Chapters (current one tinted), bookmarks | — (lyrics are plain lines, not tiles) |
| Read: library | — | Books (`BookCard`, text below, poster shape) |
| Read: progress | — | Goals and series are `Card` surfaces |
| Readers | Contents and search hits (EPUB), notes & highlights (EPUB, PDF, audio bookmarks) | — |
| Admin | Integrations (TMDB, Relay), sources (with the cloud-download switch and Remove), S3 connections, libraries (Scan, Rescan all with progress, Remove), users | Analysis switches and the desktop worker sit in `Card` surfaces; every form is a dialog |
| Profiles | The menu's profiles; the Profiles dialog lists sub-profiles with their limits | — |

`grep -rn "divide-y" apps/web/src/features` returns nothing.

## Checks

- `packages/ui/src/__tests__/list.test.tsx` covers:
  - the list is flat (no `divide-`, border or `bg-card`)
  - plain rows have no role, tabindex or hover
  - clickable rows are keyboard buttons
  - trailing controls don't trigger the row
  - `icon` renders a round avatar and wins over `leading`
  - data attributes pass through
  - `ListAvatarButton` is labelled
- `scripts/ui-shots.py` captures every section at phone and desktop sizes. Check `settings-import`,
  `listen-music` and `detail-library` when touching tiles; on the phone shots, actions should wrap
  under the text rather than squeeze it.
- Row `data-testid`s used by the E2E suites (`pending-row-*`, `track-row-*`, `playlist-card-*`,
  `playlist-entry-*`) sit on `ListRow`. If you rename one, update `tests/e2e` in the same change.
