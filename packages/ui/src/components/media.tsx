import * as React from "react";
import { ArtworkImage } from "./artwork";
import { GridArtwork, type GridArt } from "./grid-artwork";
import { CoverPlanes, titleHash } from "./cover";
import { ChevronLeft, ChevronRight, Play } from "lucide-react";
import { Progressive } from "../lib/hooks";
import { cn } from "../lib/utils";
import { useArtworkAccent } from "../lib/useArtworkAccent";
import { CARD_BLUR_LAYERS, CARD_SCRIM, EDGE_BLUR, ProgressiveBlur, progressiveBlurLayers } from "./progressive-blur";

/** Artwork frame: `circle` is a round square, for people (artists). */
type Shape = "poster" | "square" | "wide" | "circle";
const ASPECT: Record<Shape, string> = { poster: "aspect-[2/3]", square: "aspect-square", wide: "aspect-video", circle: "aspect-square" };

/** Stable hue from a string, so artwork placeholders differ per title but never change. */
export function hueOf(text: string): number {
  return titleHash(text) % 360;
}

/** Gradient stand-in for missing artwork, tinted per title. */
export function ArtPlaceholder({ seed, icon: Icon, className }: { seed: string; icon?: React.ComponentType<{ className?: string }>; className?: string }) {
  const h = hueOf(seed);
  return (
    <div
      className={cn("flex h-full w-full items-center justify-center", className)}
      style={{ background: `linear-gradient(150deg, hsl(${h} 45% 28%), hsl(${(h + 40) % 360} 55% 12%))` }}
    >
      {Icon && <Icon className="h-1/4 w-1/4 max-h-12 max-w-12 text-wash/35" />}
    </div>
  );
}


/** One tile of a {@link Collage}: a poster, or a placeholder in a hue of `seed` when it has none. */
export interface CollageTile {
  src: string | null;
  seed: string;
}

/**
 * Up to four posters filling one frame: one fills it, two split it, three put the first on the
 * left half with two stacked on the right, four make a 2x2 grid. With none, `empty` (or a
 * placeholder in a hue of `seed`) fills it.
 */
export function Collage({
  tiles,
  seed,
  empty,
  icon,
  className,
}: {
  tiles: CollageTile[];
  seed: string;
  empty?: React.ReactNode;
  icon?: React.ComponentType<{ className?: string }>;
  className?: string;
}) {
  const { available, fail } = useArtworkFailures();
  if (!tiles.length) return <>{empty ?? <ArtPlaceholder seed={seed} icon={icon} className={className} />}</>;
  return <CollageGrid tiles={tiles.slice(0, 4)} className={className} available={available} fail={fail} icon={icon} />;
}

/** A failed URL should not hide other tiles or prevent a replacement image from loading. */
function useArtworkFailures() {
  const [failed, setFailed] = React.useState<string[]>();
  const available = (src?: string | null): src is string => Boolean(src && !failed?.includes(src));
  const fail = (src: string) => setFailed((urls = []) => [...urls, src]);
  return { available, fail };
}

function CollageGrid({ tiles, icon, className, available, fail }: {
  tiles: CollageTile[];
  icon?: React.ComponentType<{ className?: string }>;
  className?: string;
} & ReturnType<typeof useArtworkFailures>) {
  const layout = ["grid-cols-1 grid-rows-1", "grid-cols-2 grid-rows-1", "grid-cols-2 grid-rows-2", "grid-cols-2 grid-rows-2"][tiles.length - 1];
  return (
    <div className={cn("grid h-full w-full gap-px bg-black/40", layout, className)} data-collage={tiles.length}>
      {tiles.map(({ src, seed }, i) => (
        <div key={`${seed}-${i}`} className={cn("relative min-h-0 min-w-0 overflow-hidden", tiles.length === 3 && i === 0 && "row-span-2")}>
          {available(src) ? (
            <ArtworkImage src={src} alt="" loading="lazy" onError={() => fail(src)} className="h-full w-full object-cover" />
          ) : (
            <ArtPlaceholder seed={seed} icon={icon} />
          )}
        </div>
      ))}
    </div>
  );
}

export interface PosterCardProps {
  title: string;
  subtitle?: React.ReactNode;
  /** Right-aligned next to the subtitle (rating, duration). */
  meta?: React.ReactNode;
  /** One image, or up to four drawn as a 2×2 mosaic (a playlist of albums). */
  art?: string | null | string[];
  /** Opt a single poster into near-viewport loading, with optional server previews. */
  gridArt?: GridArt;
  /** Instead of `art`: 1–4 posters laid out as a {@link Collage} (a collection's first four). */
  collage?: CollageTile[];
  /** Replaces the generated cover when there is no art or collage. */
  placeholder?: React.ReactNode;
  shape?: Shape;
  placeholderIcon?: React.ComponentType<{ className?: string }>;
  /** 0..1; shown as a bar in between. Pass 0 once the title is finished. */
  progress?: number;
  onClick?: () => void;
  /** Top-left overlay (format badge). */
  badge?: React.ReactNode;
  /** Top-right overlay (menu button); sits outside the main button. */
  corner?: React.ReactNode;
  /** Shows the play bubble on hover. */
  playable?: boolean;
  /**
   * Makes the play bubble its own button: the card opens a page (`onClick`) and the bubble plays.
   * Without it the bubble only marks a card whose click plays.
   */
  onPlay?: () => void;
  /** Accessible name of the separate play button. */
  playLabel?: string;
  className?: string;
  testid?: string;
  /** Extra `data-*` attributes on the card's button, e.g. `{ count: 3 }` → `data-count="3"`. */
  dataset?: Record<string, string | number | undefined>;
}

const EASE_OUT = "ease-[cubic-bezier(0.2,0.9,0.3,1)]";
const BUBBLE = "flex h-11 w-11 translate-y-2 items-center justify-center rounded-full bg-[var(--card-accent,var(--accent))] text-[color:var(--card-accent-on,var(--accent-on))] shadow-xl transition duration-300 group-hover:translate-y-0 group-focus-within:translate-y-0";
const FG_75 = "text-[color-mix(in_oklab,var(--color-foreground)_75%,transparent)]";

function ProgressBar({ pct, className, track }: { pct: number; className?: string; track: string }) {
  if (!(pct > 0 && pct < 1)) return null;
  return (
    <div className={cn("h-1 overflow-hidden rounded-full", track, className)} data-progress={pct}>
      <div className="h-full rounded-full bg-primary" style={{ width: `${pct * 100}%` }} />
    </div>
  );
}

/**
 * Details that stay folded to zero height until the card is hovered or focused (always open on
 * touch screens). Animating the row's height (grid 0fr → 1fr) makes the text above it and the scrim
 * behind it rise to make room, instead of the details just fading in place.
 */
function HoverReveal({ children }: { children: React.ReactNode }) {
  return (
    <div
      className={cn(
        "grid grid-rows-[0fr] transition-[grid-template-rows] duration-300 motion-reduce:transition-none",
        EASE_OUT,
        "group-hover:grid-rows-[1fr] group-focus-within:grid-rows-[1fr] [@media(hover:none)]:grid-rows-[1fr]",
      )}
      data-card-details=""
    >
      <div className="min-h-0 overflow-hidden">
        <div
          className={cn(
            "translate-y-1.5 opacity-0 transition duration-300 motion-reduce:transition-none",
            EASE_OUT,
            "group-hover:translate-y-0 group-hover:opacity-100 group-hover:delay-75 group-focus-within:translate-y-0 group-focus-within:opacity-100",
            "[@media(hover:none)]:translate-y-0 [@media(hover:none)]:opacity-100",
          )}
        >
          {children}
        </div>
      </div>
    </div>
  );
}

function DetailsRow({ subtitle, meta, className }: { subtitle?: React.ReactNode; meta?: React.ReactNode; className?: string }) {
  return (
    <div className={cn("flex items-center justify-between gap-2 text-xs", className)}>
      <span className="truncate">{subtitle}</span>
      {meta && <span className="shrink-0">{meta}</span>}
    </div>
  );
}

/** Scale type to each card's width: rails, phone grids and TV shelves share the same component. */
function coverTitle(title: string, shape: Shape) {
  const lines = shape === "poster" ? "line-clamp-5" : shape === "square" ? "line-clamp-3" : "line-clamp-2";
  const longWord = /\p{L}{12}/u.test(title);
  let size = "text-[clamp(0.75rem,11cqw,1.125rem)]";
  if (title.length <= 8) size = "text-[clamp(0.95rem,18cqw,2rem)]";
  else if (title.length <= 18 && !longWord) size = "text-[clamp(0.875rem,14cqw,1.5rem)]";
  else if (title.length <= 32) size = "text-[clamp(0.8125rem,12.5cqw,1.25rem)]";
  return cn(lines, size, "text-balance font-bold leading-[1.12] tracking-tight [overflow-wrap:anywhere]", longWord && "hyphens-auto");
}

// Reuse the two outer passes in dense Watch grids. Both tapers share the same maximum radius.
const [weak, strong] = progressiveBlurLayers({ direction: "up", layers: 2 });
const POSTER_BLUR = (
  <ProgressiveBlur
    direction="up"
    layers={CARD_BLUR_LAYERS}
    tint={CARD_SCRIM}
    className="prism-poster-blur absolute inset-0"
    style={{
      "--poster-weak-filter": `blur(${weak!.radius}px)`,
      "--poster-weak-mask": weak!.mask,
      "--poster-strong-mask": strong!.mask,
    } as React.CSSProperties}
  />
);

export function PosterCard({
  title,
  subtitle,
  meta,
  art,
  gridArt,
  collage,
  placeholder,
  shape = "poster",
  placeholderIcon,
  progress,
  onClick,
  badge,
  corner,
  playable = true,
  onPlay,
  playLabel,
  className,
  testid,
  dataset,
}: PosterCardProps) {
  const { available, fail } = useArtworkFailures();
  // Four covers make a mosaic; fewer show the first.
  const first = Array.isArray(art) ? art[0] : art;
  const covers = Array.isArray(art) && art.length >= 4 ? art.slice(0, 4) : null;
  const mosaic = covers?.some(available) ? covers.map((src, i) => ({ src, seed: `${title}-${i}` })) : null;
  // Explicit collages retain their layout, even if none of the tiles has an image.
  const tiles = mosaic ?? (!available(first) && collage?.length ? collage.slice(0, 4) : null);
  const source = tiles ? tiles.find((tile) => available(tile.src))?.src : available(first) ? first : null;
  const coverless = !source && (tiles !== null || placeholder == null);
  const grid = typeof art === "string" && source && !tiles ? gridArt : undefined;
  const [sampleArt, setSampleArt] = React.useState(false);
  const sampled = useArtworkAccent(!grid && sampleArt ? source ?? null : null);
  const [gridAccent, setGridAccent] = React.useState<{ url: string; accent: typeof sampled }>();
  const accent = grid && gridAccent?.url === source ? gridAccent?.accent : sampled;
  const circle = shape === "circle";
  const pct = progress ?? 0;
  const hasDetails = Boolean(subtitle || meta);
  // Keep the play target in the artwork, clear of taller fallback titles.
  const playPosition = coverless ? "@container items-start pt-[6%]" : "items-center";
  const bubble = coverless ? cn(
    BUBBLE,
    "size-[clamp(1.625rem,29cqw,2.75rem)] [&>svg]:size-1/2",
    corner && !badge && "@max-[7rem]:absolute @max-[7rem]:left-2",
    badge && corner && !onPlay && "@max-[7rem]:hidden",
  ) : BUBBLE;
  return (
    <div className={cn("group relative min-w-0", className)} data-card-text="overlay"
      onLoadCapture={grid ? undefined : () => setSampleArt(true)}
      style={accent ? { "--card-accent": accent.color, "--card-accent-on": accent.on } as React.CSSProperties : undefined}>
      <button
        type="button"
        onClick={onClick}
        className="block w-full text-left outline-none"
        data-testid={testid}
        {...(dataset && Object.fromEntries(Object.entries(dataset).map(([k, v]) => [`data-${k}`, v])))}
      >
        <div
          className={cn(
            "relative overflow-hidden bg-muted shadow-md shadow-black/20 ring-1 ring-wash/5 transition duration-300",
            "group-hover:-translate-y-1 group-hover:shadow-[0_18px_40px_-12px_color-mix(in_oklab,var(--card-accent,var(--accent))_45%,transparent)] group-hover:ring-[color:var(--card-accent,var(--accent))]/60",
            "group-focus-within:ring-2 group-focus-within:ring-[color:var(--card-accent,var(--accent))]",
            circle ? "rounded-full" : "rounded-xl",
            ASPECT[shape],
            coverless && "@container",
          )}
        >
          {tiles ? (
            <CollageGrid tiles={tiles} available={available} fail={fail} icon={source ? placeholderIcon : undefined}
              className={cn("transition duration-500 group-hover:scale-105", mosaic && "gap-0")} />
          ) : source && grid ? (
            <GridArtwork key={source} original={source} eager={grid.eager} previewJpeg={grid.previewJpeg}
              thumbnail={available(grid.thumbnail) ? grid.thumbnail : undefined}
              onError={fail} onAccent={accent => setGridAccent({ url: source, accent })} />
          ) : source ? (
            <ArtworkImage src={source} alt="" loading="lazy" onError={() => fail(source)} className="h-full w-full object-cover transition duration-500 group-hover:scale-105" />
          ) : coverless ? (
            <CoverPlanes title={title} />
          ) : placeholder}
          {playable && (onClick || onPlay) && (
            <div className={cn("absolute inset-0 flex justify-center bg-black/25 opacity-0 transition-opacity duration-300 group-hover:opacity-100 group-focus-within:opacity-100", playPosition)}>
              {!onPlay && <span className={bubble}><Play className="ml-0.5 h-5 w-5 fill-current" /></span>}
            </div>
          )}
          <div className="absolute inset-x-0 bottom-0">
            {!coverless && POSTER_BLUR}
            <div
              className={cn(
                "relative",
                coverless
                  ? "bg-[linear-gradient(transparent,#0a0b12ad_32cqw,#0a0b12e6)] px-[7cqw] pb-[7cqw] pt-[32cqw] text-white"
                  : "px-2.5 pb-2.5 text-foreground [text-shadow:0_1px_2px_color-mix(in_oklab,var(--color-background)_60%,transparent)]",
                coverless && circle && "px-[18cqw] pb-[14cqw] text-center",
              )}
              style={coverless ? undefined : { paddingTop: EDGE_BLUR.fade }}
            >
              <div data-card-title="" className={coverless ? coverTitle(title, shape) : "line-clamp-2 break-words text-sm font-medium leading-snug"}>
                {title}
              </div>
              {hasDetails && (
                <HoverReveal>
                  <DetailsRow subtitle={subtitle} meta={meta} className={coverless ? "pt-0.5 text-white/75" : cn("pt-0.5", FG_75)} />
                </HoverReveal>
              )}
              <ProgressBar pct={pct} className="mt-1.5" track={coverless ? "bg-white/20" : "bg-[color-mix(in_oklab,var(--color-foreground)_20%,transparent)]"} />
            </div>
          </div>
        </div>
      </button>
      {playable && onPlay && (
        // Touch screens have no hover to reveal it, so there a tap anywhere opens the page.
        <div className={cn("pointer-events-none absolute inset-x-0 top-0 flex justify-center transition duration-300 group-hover:-translate-y-1 [@media(hover:none)]:hidden", playPosition)} style={{ aspectRatio: shape === "poster" ? "2 / 3" : shape === "wide" ? "16 / 9" : "1 / 1" }}>
          <button type="button" aria-label={playLabel ?? `Play ${title}`} onClick={onPlay} data-testid={testid ? `${testid}-play` : undefined}
            className={cn(bubble, "pointer-events-auto opacity-0 outline-none hover:scale-105 focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-white group-hover:opacity-100 group-focus-within:opacity-100")}>
            <Play className="ml-0.5 h-5 w-5 fill-current" />
          </button>
        </div>
      )}
      {badge && <div className="pointer-events-none absolute left-2 top-2">{badge}</div>}
      {corner && <div className="absolute right-2 top-2">{corner}</div>}
    </div>
  );
}

/** Horizontally scrolling row of cards with a title; arrow buttons on pointer devices. */
export function Rail({
  title,
  action,
  children,
  itemClassName = "w-32 sm:w-40",
  className,
  testid,
}: {
  title?: React.ReactNode;
  action?: React.ReactNode;
  children: React.ReactNode;
  /** Width of each card. */
  itemClassName?: string;
  className?: string;
  testid?: string;
}) {
  const scroller = React.useRef<HTMLDivElement>(null);
  const [edges, setEdges] = React.useState({ start: true, end: true });
  const update = React.useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    setEdges({ start: el.scrollLeft <= 4, end: el.scrollLeft + el.clientWidth >= el.scrollWidth - 4 });
  }, []);
  React.useEffect(() => {
    update();
    const el = scroller.current;
    const ro = el && typeof ResizeObserver !== "undefined" ? new ResizeObserver(update) : null;
    if (el) ro?.observe(el);
    return () => ro?.disconnect();
  }, [update]);
  const page = (dir: 1 | -1) => scroller.current?.scrollBy({ left: dir * scroller.current.clientWidth * 0.85, behavior: "smooth" });

  return (
    <section className={cn("group/rail space-y-3", className)} data-testid={testid}>
      {(title || action) && (
        <div className="flex items-center justify-between gap-3">
          {title && <h2 className="text-lg font-semibold tracking-tight">{title}</h2>}
          <div className="flex items-center gap-1">
            {action}
            <div className="hidden gap-1 [@media(pointer:fine)]:flex">
              <button type="button" aria-label="Scroll left" disabled={edges.start} onClick={() => page(-1)} className="rounded-full p-1.5 text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-30">
                <ChevronLeft className="h-4 w-4" />
              </button>
              <button type="button" aria-label="Scroll right" disabled={edges.end} onClick={() => page(1)} className="rounded-full p-1.5 text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-30">
                <ChevronRight className="h-4 w-4" />
              </button>
            </div>
          </div>
        </div>
      )}
      <div
        ref={scroller}
        onScroll={update}
        className={cn(
          "prism-stagger -mx-3 flex snap-x gap-3 overflow-x-auto scroll-px-3 px-3 pb-3 pt-1 [scrollbar-width:none] md:-mx-1 md:gap-4 md:px-1 [&::-webkit-scrollbar]:hidden",
          "[&>*]:shrink-0 [&>*]:snap-start",
        )}
      >
        <Progressive first={RAIL_FIRST}>
          {React.Children.map(children, (child) => (child ? <div className={itemClassName}>{child}</div> : null))}
        </Progressive>
      </div>
    </section>
  );
}

const GRID: Record<Shape, string> = {
  poster: "grid-cols-3 sm:grid-cols-4 md:grid-cols-5 lg:grid-cols-6",
  square: "grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5",
  wide: "grid-cols-1 sm:grid-cols-2 lg:grid-cols-3",
  circle: "grid-cols-3 sm:grid-cols-4 md:grid-cols-5 lg:grid-cols-6",
};

/** Cards a rail renders in its first frame (a wide screen's worth); the rest follow a batch per frame. */
const RAIL_FIRST = 8;
/** Cards a grid renders in its first frame (about three rows); the rest follow a batch per frame. */
const GRID_FIRST = 18;

export function MediaGrid({ shape = "poster", className, children, ...props }: { shape?: Shape } & React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div className={cn("grid gap-3 md:gap-4", GRID[shape], className)} {...props}>
      <Progressive first={GRID_FIRST} step={12}>{children}</Progressive>
    </div>
  );
}
