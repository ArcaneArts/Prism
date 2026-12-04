# Text on cards: on the art, below it, beside it, or on hover

Where a card's text goes, what is always visible, and what only shows on hover. This is an
opinionated default; follow it unless a screen has a reason not to, and write the reason down.

Code: `PosterCard` and `MediaGrid` in `packages/ui/src/components/media.tsx`, prop
`text: "overlay" | "below"` (type `CardText`). The overlay scrim is the edge blur from
`docs/EDGE_BLUR.md`. Text-first rows are list tiles from `docs/LIST_TILES.md`.

## The question that decides it

**What tells people which item this is: the picture or the words?**

- If the picture does (a movie poster, a show's key art), the art is the card and the text goes
  on it, kept to the minimum.
- If the words do as much or more (a book's author, an album's artist, a collection's name), the
  text goes below the art, all of it visible.
- If the words do and the picture is only a hint, it isn't a card. It's a list tile with a small
  image beside the text.

A second check: **do several items share the same art?** Episodes of one podcast, tracks on one
album and chapters of one book all have the same cover. The art can't tell them apart, so it can't
carry their identity. Use text below, or more often list tiles.

## Three tiers of information

Sort every field before placing anything.

| Tier | What | Where |
| --- | --- | --- |
| **1. Identity and state** | What it is and where *you* are with it: the title, play or read progress, a status that needs action (failed, new episodes, offline copy) | Always visible |
| **2. Detail** | Helps you choose, but you don't need it to recognize the item: year, rating, duration, episode count, author when the cover already shows it | On the card. On the art: revealed on hover. Below the art: always visible. |
| **3. Depth** | Overview, cast, genres, file info, actions beyond play | Never on the card. The detail dialog or page. |

Rules of thumb:
- **Progress is tier 1.** It's personal and it's the reason to click ("continue"). It's never
  hover-only.
- **The title is tier 1 even on posters.** Many posters print the title in a stylized way, or not
  at all, or it's unreadable at 160px wide. Show it in plain text.
- **Anything people compare across items is tier 1 for that screen.** Sort by year, and year
  becomes always-visible. Filter by author, and author shows. Hover-only details can't be scanned
  across a grid.
- **One line of tier 2, at most.** Two short values: `subtitle` on the left, `meta` on the right.
  If you want more, it's tier 3.

## Placements

### On the art (`text="overlay"`)

The art fills the whole card. The title and progress sit on its bottom edge over a blurred,
dimmed scrim that tapers back to sharp art. Tier 2 unfolds under the title on hover.

Use it when:
- The art is unique per item and recognizable: movies, shows, featured or hero items.
- The set is for browsing (rails, library grids), where scanning pictures is the point.
- Cards share one aspect ratio, so the overlays line up.

Bias: **Watch uses overlay** for movies and shows.

Rules:
- At rest, show the title (one line, truncates) and the progress bar if there is one. Nothing else.
  Keep the overlay as short as possible so the art stays the card.
- Always use the scrim (`ProgressiveBlur`, `CARD_SCRIM`, `CARD_BLUR_LAYERS`), never a flat black
  gradient or a solid band.
- Text uses theme colors (`--color-foreground`, 75% for details) so a light theme flips them.
- The top of the card is for badges (`badge`, `corner`), not text.

### Below the art (`text="below"`)

The art is a rounded tile; the title and one detail line sit under it with no box, always visible.
The progress bar sits on the art's bottom edge, because it belongs to the media.

Use it when:
- The text matters as much as or more than the art: books (author), albums (artist), audiobooks
  (author, narrator), podcasts (show, host), collections (name and count).
- Covers are often generic, typographic, user-made or missing (placeholder-heavy libraries).
- Tier 2 must be scannable across the grid (sorted or compared by it).
- The art is square or text-heavy, where an overlay would cover what the cover says.

Bias: **Listen and Read use below.** Collections use below, because their name is user-chosen and
their art is borrowed from a member.

Rules:
- Title one line, details one line in `text-muted-foreground`.
- No hover reveal here. Everything already has room, and hiding text below the art only adds
  motion.
- Use `<MediaGrid text="below">` so rows get vertical room for the text.

### Beside the art (a list tile)

A small image on the left and the text taking the width: `ListRow` with the art as `leading`
(40×56 for posters, 40×40 for square art). This is a list, not a card. See `docs/LIST_TILES.md`.

Use it when:
- The text is the content and the image is a reminder: episodes in a season (title, overview,
  duration), search results, continue-reading with a page count, tracks with a cover, the upload
  queue.
- Items share art (episodes, tracks, chapters).
- There are actions per item (identify, remove, reorder).
- There are two or more lines of text people read, such as an overview.

### Text only

No art at all: list tiles. Settings, files, sources, users.

### Hero and featured cards

A single large item is the one exception to "tier 2 on hover". It has room, so it shows tier 1 and
tier 2 together, and sometimes a short tier-3 overview and buttons. It uses the same edge-blur
scrim behind the text. Never use a hero layout in a grid.

## Choosing, by content

| Content | Placement | Always visible | On hover |
| --- | --- | --- | --- |
| Movie | On the art | Title, progress | Year, rating |
| Show | On the art | Title, progress (next episode) | Year, rating or season count |
| Video podcast episode | Beside (list tile), or below if browsing shows | Episode title, show, progress | — |
| Collection | Below | Name, title count | — |
| Album | Below | Title, artist | — |
| Audiobook | Below | Title, author, progress | — |
| Book | Below | Title, author, progress | — |
| Podcast show | Below | Name, host or latest episode | — |
| Episode, track, chapter | Beside or text only (list tile) | Title, duration, progress | — |
| Featured or hero | On the art, large | Title, year, rating, overview, buttons | — |

If a screen isn't listed, use the deciding question: picture identifies → overlay; words matter as
much → below; words are the content → beside.

## Mixing

- **One placement per rail or grid.** Don't mix overlay and below cards in the same row; heights
  and rhythm break.
- **Pages can mix.** The Watch home can show movie rails with overlay and a collections rail with
  text below.
- **Same content, same placement everywhere.** A movie looks the same on the home rail, in the
  Movies grid and in a collection.

## Hover reveal

Only for overlay cards, and only for tier 2.

What it does:
- On hover or keyboard focus, the details row unfolds under the title. The title, progress bar
  and the blurred scrim rise together to make room.
- On touch screens (`@media (hover: none)`) the details are always shown, because there is no hover
  and the information still has to be reachable.
- With `prefers-reduced-motion`, it opens and closes instantly.

How it moves:
- **Animate the space, not just the text.** The row's height goes from 0 to its natural height
  (`grid-template-rows: 0fr → 1fr`, 300ms, `cubic-bezier(0.2, 0.9, 0.3, 1)`). Since the overlay is
  anchored to the bottom, everything above it slides up as the space opens.
- **Make room, then fill it.** The details themselves slide up 6px and fade in, 75ms after the
  space starts opening. It reads as one motion: the title lifts, and the details rise into the gap.
- **Fold back without a delay** when the pointer leaves, so moving across a grid doesn't leave a
  trail of half-open cards.
- It runs alongside the card's own hover (lift 4px, art zoom 5%, accent glow and ring, play bubble).
  Those belong to every card in either placement.

Why not a crossfade: fading details in place means either the space is always reserved (the overlay
is never short) or the text pops into a gap that appears instantly. Animating the height is what
makes it look like the card is opening.

Don't:
- Don't put tier 1 behind hover (title, progress, a status that needs action).
- Don't put buttons in the reveal. The card click and the play bubble are the actions. More actions
  go in a `corner` menu or the detail view.
- Don't animate `max-height` (the timing is wrong for any content shorter than the max), and
  don't measure heights in JavaScript. Use the grid-row technique (`HoverReveal` in `media.tsx`).
- Don't change `line-clamp` or font size on hover; those can't animate and the title jumps.
- Don't delay the reveal by more than about 100ms; it should feel like the card answered the
  pointer.
- Don't add hover reveals to below-the-art cards or list tiles.

## Using it

```tsx
import { MediaGrid, PosterCard, Rail } from "@prism/ui";

// Art identifies it: title and progress on the art, year and rating on hover.
<MediaGrid>
  {movies.map((m) => (
    <PosterCard key={m.id} title={m.title} subtitle={m.year} meta={`★ ${m.rating}`} art={m.poster}
      progress={m.progress} onClick={() => play(m)} />
  ))}
</MediaGrid>

// Words matter as much: everything below the art, always visible.
<MediaGrid shape="square" text="below">
  {albums.map((a) => (
    <PosterCard key={a.id} text="below" shape="square" title={a.title} subtitle={a.artist}
      meta={a.year} art={a.cover} onClick={() => open(a)} />
  ))}
</MediaGrid>

// Words are the content: a list tile with the art beside it.
<List>
  {episodes.map((e) => (
    <ListRow key={e.id} leading={<img src={e.still} className="h-10 w-16 rounded-md object-cover" alt="" />}
      title={e.title} detail={e.overview} trailing={<span className="text-xs text-muted-foreground">{e.duration}</span>}
      onClick={() => play(e)} />
  ))}
</List>
```

## Where Prism is today

- **Watch movies and shows:** `PosterCard` with the default overlay. Done.
- **Collections** (`CollectionsRow`): still overlay. Should be `text="below"`, because the name is
  user-chosen and the art is borrowed.
- **Watch video podcasts:** overlay. Episodes of one show share art, so they should be list tiles,
  or `text="below"` when browsing shows.
- **Listen albums, audiobooks and continue listening** (`AudioCard` in `features/listen/`):
  `PosterCard text="below"`, square (audio covers are square). Albums show the artist with the year
  as `meta`; audiobooks show the author and progress. Placeholder icon by kind.
- **Read books** (`BookCard` in `features/read/`): `PosterCard text="below"`, poster shape (book
  covers are portrait). Author below, read percentage as `meta`, progress on the cover's edge,
  format/DRM badges top-left and the shelf menu top-right in `corner`.
- **Tracks, podcast episodes, chapters, playlist entries, annotations:** list tiles, per "Beside the
  art". Podcast shows have no card of their own yet; episodes are listed directly.
- **Import: Pending rows and Identify candidates:** list tiles with the cover beside the text
  (`CoverThumb`, falling back to a kind icon when the image fails). People compare titles, years
  and confidence here, so the words lead and the art only confirms.

## Checks

- `packages/ui/src/__tests__/media.test.tsx` covers:
  - overlay text sits on the art over 5 blur layers
  - the details row is folded with an animated grid row
  - the details row and the progress bar are omitted when empty or finished
  - `text="below"` puts all the text under the art with no scrim or reveal
- To review the motion, slow animations in Chromium with the DevTools protocol
  (`Animation.setPlaybackRate`, 0.1) and capture frames while hovering. The title should rise
  continuously, never jump.
