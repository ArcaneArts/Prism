# Edge blur

How Prism does a blur that tapers off at an edge (the bar's "edge blur"), why it's built this way,
when to use it, and the locked-in values. Read this before adding any blurred surface.

Code: `packages/ui/src/components/progressive-blur.tsx` (`ProgressiveBlur`, `BarBlur`,
`EDGE_BLUR`, `BAR_TINT`, `progressiveBlurLayers`), hooks `useScrolled` and `useContentBelow` in
`packages/ui/src/lib/hooks.ts`, all exported from `@prism/ui`. Tests:
`packages/ui/src/__tests__/progressive-blur.test.tsx` and `hooks.test.tsx`. Reference uses: the app
header in `apps/web/src/App.tsx`, the phone tab bar (`BottomTabBar` in
`apps/web/src/components/Navigation.tsx`) and the mini player bar
(`apps/web/src/features/listen/player/MiniBar.tsx`).

## The goal

Where a blurred surface meets sharp content, the blur must thin out: the blur radius goes from
full strength down to nothing over a short distance, the way Apple's bars do. It must not be a
full-strength blur whose opacity fades out.

## Why the obvious version is wrong

The obvious way is one element with `backdrop-filter: blur(16px)` plus a `mask-image` gradient to
transparent. That is a crossfade between two images: the 16px blur and the sharp backdrop. Halfway
down the fade you see a 50% sharp copy laid over a 50% blurred copy, so sharp edges and text
"ghost" through. The radius never changes; only the opacity of the blur does. That ghosting is
what this component exists to avoid.

## How it works

`ProgressiveBlur` renders a stack of absolutely positioned layers, each with its own
`backdrop-filter: blur(r)` and its own mask.

**Radii.** With `n` layers and strength `maxBlur`, layer `k` (0 = weakest) has

    r_k = maxBlur * ((k + 1) / n) ^ curve

With the defaults (n = 8, maxBlur = 16, curve = 2) that's **0.25, 1, 2.25, 4, 6.25, 9, 12.25,
16 px**. The quadratic curve keeps the blur strong near the bar and spends more of the taper on
small radii, where the eye notices steps.

**Masks (cumulative, not bands).** Measure the taper with `t` from 0 (strong edge) to 1 (weak edge).
Layer `k` is fully opaque from the strong edge up to `p_k = 1 - (k + 1) / n`, then ramps to
transparent at `p_k + 1/n`:

    layer k mask: linear-gradient(<direction>, black <p_k>, transparent <p_k + 1/n>)

The strongest layer covers the least and the weakest covers the most.

**Paint order.** Layers paint weakest first and strongest last. At any point `t` between two
neighbouring steps, every weaker layer is fully opaque (only the strongest of those shows), the next
stronger layer is partially transparent (alpha `a` from its ramp), and every stronger layer beyond
is transparent. What you see is

    a * blur(r_{j+1}) + (1 - a) * blur(r_j)

a blend of two neighbouring radii, never "blur vs. sharp". Across 8 steps that reads as one
continuous radius going from 16px to ~0. Only the last step blends the 0.25px blur with the sharp
backdrop, and at 0.25px they're indistinguishable.

**Taper length (`fade`).** Gradient stops are written as `calc(100% - <fade> * (1 - f))`. So the
taper occupies the last `fade` of the element, measured back from the weak edge, and everything
before it is at full `maxBlur`. That lets one element be "full blur behind the bar, then a 3rem
taper below it". `fade="100%"` makes the whole element the taper (plain percentages are emitted then).

**Tint.** An optional `tint` colour lays over the blur and fades with it, using 8 eased stops
(smoothstep: alpha = 1 - (3f² - 2f³)) built with `color-mix(in oklab, <tint> X%, transparent)`.
The easing avoids the visible band a linear alpha ramp leaves where it ends. oklab mixing keeps it
from going grey or muddy part-way.

**Platform details.**
- Each layer sets both `backdrop-filter` / `-webkit-backdrop-filter` and `mask-image` /
  `-webkit-mask-image`. WKWebView (the Tauri macOS app and the Capacitor iOS app) needs the
  prefixed forms.
- The root is `pointer-events: none` and `aria-hidden`, so it never intercepts clicks or reaches
  screen readers.

## The backdrop rule (the technical catch)

`backdrop-filter` blurs whatever is painted behind the element *within its backdrop root*. An
ancestor with any of `backdrop-filter`, `filter`, `opacity < 1`, `mask`/`clip-path`,
`mix-blend-mode` (or `will-change` on those) becomes a backdrop root. Inside it, the blur only sees
that ancestor's own contents.

Consequences:
- **The bar itself must not blur or tint.** The header used to be
  `bg-background/85 backdrop-blur`. With the layers inside it, they would have seen only the
  header's own (empty) contents and blurred nothing. So the header lost its background and blur,
  and `BarBlur` became its background layer.
- **Placement.** Put the component inside a positioned parent as `absolute … -z-10`. A sticky or
  fixed bar with `z-index` makes a stacking context, but that's not a backdrop root, so the
  negative z-index keeps the blur behind the bar's buttons and text while it still samples the
  page underneath.
- **Overhang.** The taper overhangs the bar: the element is `calc(100% + 3rem)` tall. Because the
  bar is a higher stacking context (`z-30`), the overhang paints over the page content below the
  bar.
- **Inside a card** the rule works in your favour. If the card (or an entrance animation's
  `opacity`) makes the card a backdrop root, the blur samples the card's contents, which is exactly
  the image you want blurred. Just make sure the image is inside the card and painted before the
  blur.

## Locked defaults

These are constants in code. Don't retype the numbers; use the exports.

`EDGE_BLUR` (the `ProgressiveBlur` / `progressiveBlurLayers` defaults):

| Setting | Value | Meaning |
| --- | --- | --- |
| `direction` | `"down"` | Side the blur fades towards (`down`, `up`, `left`, `right`). |
| `maxBlur` | `16` (px) | Radius at the strong edge. |
| `layers` | `8` | Steps: 0.25, 1, 2.25, 4, 6.25, 9, 12.25, 16 px. |
| `curve` | `2` | Quadratic radius curve. |
| `fade` | `"3rem"` | Taper length past the strong area. |

`BAR_TINT` = `color-mix(in oklab, var(--color-background) 85%, transparent)`: the bar tint, which
is the app background at 85% (`--color-background` is `#09090b`).

`CARD_SCRIM` = `color-mix(in oklab, var(--color-background) 45%, transparent)`: the tint behind text
on artwork. It dims the art in the dark theme and would lighten it in a light one.

`CARD_BLUR_LAYERS` = `5`: layers for in-card scrims (radii 0.64, 2.56, 5.76, 10.24, 16 px). Grids
show dozens of cards, so they use fewer passes than a bar.

`BarBlur` (a blurred bar's material, built on the above):

| Setting | Value |
| --- | --- |
| `edge` | `"bottom"` (top bar, tapers below it) or `"top"` (bottom bar, tapers above it). |
| `overhang` | `true`: the element is `calc(100% + 3rem)`; `false`: `100%` (taper stays inside the bar). |
| `taper` | `true`; `false`: one full-strength layer over the bar, no taper, `overhang` ignored (a bar with another blurred bar against its edge). |
| `tint` | `BAR_TINT` |
| Overhang transition | `transition-[height] duration-300 ease-out` |
| Position | `absolute inset-x-0 -z-10`, plus `top-0` or `bottom-0` from `edge` |

`useScrolled(threshold = 1)` is true once `window.scrollY > 1`. The header passes it as
`overhang`, so the taper only reaches past the bar once content is under the bar. At rest the
taper sits inside the bar over the plain page background, where it's invisible. That keeps the
"N pending" chip and the top of the hero, which sit right below the bar, sharp.

`useContentBelow(threshold = 1)` is the bottom-edge counterpart: true while the page continues more
than 1px past the bottom of the viewport. Bottom bars pass it as `overhang`, so the taper reaches
above the bar only while content is under it. Scrolled to the end, the last row sits above the bar
(the page's bottom padding is under it) and stays sharp. It re-measures on scroll, resize and when
the page's content changes size.

How the values were chosen: the candidates were rendered side by side in headless Chromium over
sharp, high-contrast text and colour blocks, against a single masked blur.
- 2.5rem fade: too abrupt.
- 4rem fade with curve 1.5 and 10 layers, or with a 24px radius: smeared too far.
- 3rem / curve 2 / 8 layers / 16px: kept.

## When to use it

1. **Every blurred top bar uses `BarBlur`.** If a header is see-through and blurred, its material
   is `<BarBlur overhang={useScrolled()} />`. Never hand-roll `backdrop-blur` plus a background on a
   bar; that brings back the hard edge and the inconsistency.
2. **No blurred bar, no edge blur.** A solid, opaque bar doesn't get an edge blur bolted on. The
   edge blur is only the transition out of a blur that already exists.
3. **Anywhere a blurred region meets unblurred content, taper it with `ProgressiveBlur`.** No blur
   should end in a hard line. The main case beyond bars: **text over a full-bleed image on a card.**
   - Let the image fill the card edge to edge.
   - Blur only the area behind the text.
   - Taper that blur back into the sharp image, optionally with a tint fading back to the image.
   - This replaces both the hard-edged blur box and the flat dark gradient scrim. The text gets a
     calm, legible background, and the artwork stays full bleed.
4. **Bottom bars** use `<BarBlur edge="top" overhang={useContentBelow()} />`; **side panels** use
   `ProgressiveBlur` with `left` or `right`. Same values, other direction.
5. **Stacked bars are one surface.** When the mini player sits on the phone tab bar, only the top
   one (the mini bar) carries the taper. The tab bar renders `BarBlur taper={false}`: one 16px
   layer and the tint over the whole bar, with no taper inside it (a tapering bar would let content
   show through sharp at its top edge) and no overhang into the mini bar. Both use `BAR_TINT`, so
   there's no seam between them.

When not to use it:
- Behind something that isn't over moving or detailed content (it costs GPU for no visible effect).
- Inside an ancestor that's a backdrop root when the thing you want blurred is *outside* that
  ancestor.
- Hundreds of times in a long list without checking. Each instance is one blur pass per layer. In-card
  scrims use `CARD_BLUR_LAYERS` (5); a 120-card `PosterCard` grid scrolled at 16.7ms per frame in
  headless Chromium, the same as with the blur off. Measure again before adding blur elsewhere in
  long lists.

## Composing it

There is one implementation. Build on it; never copy the technique into another component.

**A blurred top bar** (reference: `App.tsx`):

```tsx
import { BarBlur, useScrolled } from "@prism/ui";

const scrolled = useScrolled();
<header className="sticky top-0 z-30 pt-[var(--app-inset-top)]">
  <BarBlur overhang={scrolled} />
  {/* bar content */}
</header>
```

The bar element itself has no background, blur, filter, opacity or mask.

**A bottom bar** (reference: `BottomTabBar`):

```tsx
import { BarBlur, useContentBelow } from "@prism/ui";

const contentBelow = useContentBelow();
<nav className="fixed inset-x-0 bottom-0 z-40 pb-[env(safe-area-inset-bottom)]">
  <BarBlur edge="top" overhang={contentBelow} />
  {/* tabs */}
</nav>
```

**Text over a full-bleed image in a card** (the scrim is strong at the bottom and fades up). The
reference is `PosterCard` in `packages/ui/src/components/media.tsx`, which pads the text block by
`EDGE_BLUR.fade` on top and puts the blur `absolute inset-0` behind it, so the scrim always fits the
text and grows with it:

```tsx
import { ProgressiveBlur } from "@prism/ui";

<div className="relative flex min-h-64 flex-col justify-end overflow-hidden rounded-xl">
  <img src={art} className="absolute inset-0 h-full w-full object-cover" alt="" />
  {/* The text block is ~6rem tall; the blur covers it plus a 3rem taper above it. */}
  <ProgressiveBlur
    direction="up"
    className="absolute inset-x-0 bottom-0 h-[calc(6rem+3rem)]"
    tint="color-mix(in oklab, black 35%, transparent)"
  />
  <div className="relative p-4">{/* title, meta */}</div>
</div>
```

- Here the blur sits in the card's own stacking order, above the image and below the text.
- Pick the tint per surface. Black at about 35% for legibility over bright art, `BAR_TINT` to blend
  into the app background, or none when the blur alone is enough.

**Custom geometry:** use `progressiveBlurLayers({ ... })`, which returns `{ radius, mask }[]`, only
when the component can't express the shape. Keep the `EDGE_BLUR` values.

## How the header uses it (summary of the change)

- The macOS desktop window uses an overlay title bar (`titleBarStyle: "Overlay"` in
  `apps/desktop/src-tauri/tauri.conf.json`). The page draws under the native "Prism" title and
  traffic lights, and the header grows into that strip through `--app-inset-top`. Title bar and
  header are one blurred surface with no seam.
- The header's bottom divider (`border-b`) was removed. The edge blur is the separation now.
- The header's `bg-background/85 backdrop-blur` became `<BarBlur overhang={scrolled} />` (same
  85% tint, 16px blur, plus the 3rem taper).

## Checks

- `packages/ui` tests cover the radius sequence, the cumulative mask order, `fade` stops, the locked
  defaults, `BarBlur` overhang and edge placement, and that the component doesn't catch pointer
  events.
- `scripts/ui-shots.py` captures `watch-home` and `listen-music` at rest, scrolled
  (`*-scrolled.png`) and scrolled to the end (`*-end.png`), plus `*-listen-mini-player-scrolled.png`.
  On phones those show the tab bar and mini bar tapers over content and inside the bar at the end.
  Review them when touching a bar.
- Phase 1 Playwright E2E passes with the new header.
