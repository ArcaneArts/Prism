# Prism UI

The web app (`apps/web`) is also the desktop (Tauri) and mobile (Capacitor) UI. Shared building
blocks live in `packages/ui` and are imported from `@prism/ui`. Screens in `apps/web` compose them;
they shouldn't style their own dialogs, menus, selects or checkboxes.

## Layout rules

- The mode menu (Watch, Listen, Read, Import, Admin) sits top-left. Wide screens show the mode's
  sections as header tabs; phones show them as a bottom tab bar.
- Page actions go in the header, top-right, through `<PageActions>`. An action that needs input
  opens a `Dialog`. Don't put input forms inline in cards.
- No filler subtext. Labels name the thing; hints only when the field is easy to get wrong.
- Phone inputs stay at 16px so iOS doesn't zoom. Respect safe areas (`env(safe-area-inset-*)`).

## Accent colors

Each mode and section has an accent, set as `--accent` / `--accent-on` on `:root` by
`applyAccent(accentFor(mode, section))` in `apps/web/src/lib/navigation.ts`. Both are registered
with `@property` so a section change crossfades over 450ms.

| Where | Accent |
| --- | --- |
| Watch: Movies | red |
| Watch: Shows | green |
| Watch: Podcasts | purple |
| Listen: Music, Playlists, Queue, Stats | green |
| Listen: Audiobooks | orange |
| Listen: Podcasts | purple |
| Read | blue |
| Everything else | Prism violet |

Use the theme names, never raw colors, for anything that should follow the accent:
`bg-primary`, `text-primary-foreground`, `ring-ring`, and the `tint-200` … `tint-950` scale
(color-mix of the accent with black or white).

## Components

| Component | Use it for |
| --- | --- |
| `Button`, `ActionButton`, `IconButton` | Actions. `ActionButton` collapses to an icon on phones; `IconButton` always has an `aria-label`. |
| `Dialog` | Any form or detail view over the page. Bottom sheet on phones, centered card on wider screens. Escape and the backdrop close it, the first field gets focus, `onSubmit` wraps the body in a form, `error` shows above the footer. |
| `Sheet` | Full-screen surfaces: the video player and the readers. |
| `Menu`, `MenuItem`, `MenuLabel`, `MenuSeparator` | Dropdowns. Portaled with fixed positioning so nothing clips them; arrow keys move between items. `selected` makes an item a checked radio item. |
| `Tabs`, `CountBadge` | Header section tabs with the sliding pill. |
| `Field`, `Input`, `Select`, `Segmented` | Form fields. `Select` keeps the native picker (better on phones); `compact` matches small toolbar buttons. |
| `Checkbox`, `Switch` | Booleans. `Switch` for settings that apply right away, `Checkbox` for choices inside a form or list. Both render a real checkbox, and `data-testid` lands on the input. |
| `List`, `ListRow`, `SectionHeader`, `Toolbar` | Settings and admin lists, collection contents, any row-based view. |
| `PosterCard`, `Rail`, `MediaGrid`, `ArtPlaceholder` | Artwork-first media. `PosterCard` lifts and glows in the accent on hover; `ArtPlaceholder` gives missing art a stable per-title gradient. |
| `EmptyState`, `Skeleton`, `ProgressBar` | Empty, loading and progress states. |
| `ProgressiveBlur` | Blur whose radius thins out towards one edge (bars over scrolling content). See below. |
| `Toaster`, `toast`, `errorText` | Transient feedback. Put `errorText(err)` in a dialog's `error` when the user can fix it, and in a toast otherwise. |
| `PageActionsSlot`, `PageActions` | Header actions, portaled into the app header. |

Hooks in `@prism/ui`: `useEscape`, `useOutsidePointer`, `useScrollLock` (ref-counted, so stacked
dialogs are fine), `useReducedMotion`, `useLatest`, `useScrolled` (true once the window has
scrolled; used to show a bar's scroll-edge effect only while content is under it).

## Data layer

All TanStack Query keys and domain hooks live in `apps/web/src/lib/queries.ts`.

- **Query keys:** Never write raw string-array `queryKey: ["..."]` literals in feature or component
  files. Import `queryKeys` or a domain hook (`useLibraries`, `useWatchHome`, `useListenHome`,
  `useReadHome`, `useSources`, `useUsers`, etc.) from `lib/queries`.
  - Grep invariant: `grep -rn 'queryKey: \[' apps/web/src/components apps/web/src/features` returns no matches.
- **Mutations & async actions:** Use `useAppMutation` (for TanStack mutations) or `runAction` (for
  async click/submit handlers). Both guarantee errors are surfaced via `toast(errorText(err), "error")`
  or routed into a dialog's inline `error` state (`onError` / `setError`) — never silently dropped.

## Motion

`packages/ui/src/styles.css` defines the entrance animations: `prism-fade-in` (backdrops),
`prism-rise-in` (dialogs, toasts), `prism-pop-in` (menus), and `prism-stagger` (children of a
grid fade in one after another). `prefers-reduced-motion` turns all of them off.

Effects are welcome here; this is a media app. Keep them away from places where they cost
something: readers keep effects off, and the video player pauses them while playing.

### Progressive blur (`ProgressiveBlur`)

A single `backdrop-filter` faded out with a mask doesn't taper: it crossfades a full-strength blur
with the sharp backdrop, so you see sharp edges ghosting through. `ProgressiveBlur` makes the radius
itself thin out, the way Apple's bars do:

- It stacks `layers` (default 8) backdrop-blurred layers. Radius `k` is `maxBlur * ((k+1)/n)^curve`
  (default 16px, curve 2: 0.25px … 16px).
- Layer `k` is masked to cover the element from the strong edge up to its own point, then ramps to
  transparent over one step. Drawn weakest first, any point shows exactly two neighbouring radii
  crossfading, so the visible blur goes smoothly from `maxBlur` down to nothing.
- `fade` limits the taper to the last part of the element (any CSS length); before it the blur stays
  at `maxBlur`. `tint` adds a colour that fades out with it on an eased curve (no band where it
  ends). `direction` is the side it fades towards: `down`, `up`, `left`, `right`.

It blurs what's behind it, so use it as a background layer (`absolute … -z-10` inside a positioned
container) and let it overhang the edge that should fade. Don't nest it inside anything with
`backdrop-filter`, `filter`, `opacity < 1` or a mask: those isolate the backdrop and the blur sees
nothing. The app header in `App.tsx` is the reference use:

```tsx
const scrolled = useScrolled();
<header className="sticky top-0 z-30 pt-[var(--app-inset-top)]">
  <ProgressiveBlur
    className="absolute inset-x-0 top-0 -z-10 transition-[height] duration-300 ease-out"
    style={{ height: scrolled ? "calc(100% + 3rem)" : "100%" }}
    fade="3rem"
    maxBlur={16}
    tint="color-mix(in oklab, var(--color-background) 85%, transparent)"
  />
  …
</header>
```

The tail only overhangs the bar once the page scrolls, so content sitting just below the bar at
rest isn't blurred. A bottom bar would use `direction="up"` and overhang upward.

### React Bits Starter effects (`apps/web/src/effects/`)

Four `@reactbits-starter` (`-tw`) components are installed into `apps/web/src/components/react-bits/`
and exposed through accent-aware, reduced-motion-aware, lazy wrappers in `apps/web/src/effects/`:

| Component | Wrapper | Where used | Why |
| --- | --- | --- | --- |
| `silk-waves-tw` | `AmbientWaves` (lazy WebGL chunk + CSS glow fallback) | Auth screen backdrop, Watch hero ambient layer | Gives a cinema-like moving light field derived from the active section `--accent`; unmounts automatically while any player/reader is open or under `prefers-reduced-motion`. |
| `depth-card-tw` | `TiltFeatureCard` (0 extra deps) | Featured/spotlight cards on Watch & Listen | Subtle 3D perspective tilt on pointer hover; disabled automatically on mobile/touch and reduced motion. |
| `staggered-text-tw` | `HeroTitleReveal` (lazy `motion` chunk) | Watch hero title | Clean word-stagger headline reveal when featured media changes. |
| `luminous-type-tw` | `LuminousHeading` (0 extra deps) | Auth wordmark, Listening Stats hero numbers | Drifting accent-tinted spotlight shimmer without adding any runtime dependency. |

`<EffectsProvider paused={Boolean(activePlayback || activeBook)} accentHex={...}>` in `App.tsx`
is the single switch that pauses/unmounts ambient effects during playback, Watch Party, or reading.

## Tests

`packages/ui` has Vitest + Testing Library tests under `src/__tests__` (jsdom). The Playwright
suites in `tests/e2e` drive the app by `data-testid`. When you change an ID or a flow, update those
suites in the same change.

## Screenshots

`python3 scripts/ui-shots.py OUT_DIR` starts a scratch worker with a mock TMDB, seeds a library,
and screenshots every mode, section and dialog at phone (390×844) and desktop (1280×800) sizes.
It needs a built worker (`cargo build -p prism-worker`), ffmpeg, and Playwright for Python. Use `--only phone` or
`--only desktop` to halve the run.
