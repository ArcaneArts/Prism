import * as React from "react";
import { ChevronLeft, ChevronRight, Play } from "lucide-react";
import { cn } from "../lib/utils";
import { CARD_BLUR_LAYERS, CARD_SCRIM, EDGE_BLUR, ProgressiveBlur } from "./progressive-blur";

type Shape = "poster" | "square" | "wide";
const ASPECT: Record<Shape, string> = { poster: "aspect-[2/3]", square: "aspect-square", wide: "aspect-video" };

/** Stable hue from a string, so artwork placeholders differ per title but never change. */
export function hueOf(text: string): number {
  let h = 0;
  for (let i = 0; i < text.length; i++) h = (h * 31 + text.charCodeAt(i)) >>> 0;
  return h % 360;
}

/** Gradient stand-in for missing artwork, tinted per title. */
export function ArtPlaceholder({ seed, icon: Icon, className }: { seed: string; icon?: React.ComponentType<{ className?: string }>; className?: string }) {
  const h = hueOf(seed);
  return (
    <div
      className={cn("flex h-full w-full items-center justify-center", className)}
      style={{ background: `linear-gradient(150deg, hsl(${h} 45% 28%), hsl(${(h + 40) % 360} 55% 12%))` }}
    >
      {Icon && <Icon className="h-1/4 w-1/4 max-h-12 max-w-12 text-white/35" />}
    </div>
  );
}

/**
 * Where a card's text goes (see docs/CARD_TEXT.md):
 * - `overlay`: on the bottom of the art over an edge-blur scrim. Title and progress always show;
 *   `subtitle`/`meta` unfold on hover. For art-first content where the art identifies the item
 *   (movies, shows).
 * - `below`: under the art, all of it always visible. For content where the text matters as much as
 *   or more than the art (books, albums, podcasts, collections, anything compared by its details).
 */
export type CardText = "overlay" | "below";

export interface PosterCardProps {
  title: string;
  subtitle?: React.ReactNode;
  /** Right-aligned next to the subtitle (rating, duration). */
  meta?: React.ReactNode;
  art?: string | null;
  shape?: Shape;
  /** Where the text goes. Default `overlay`. */
  text?: CardText;
  placeholderIcon?: React.ComponentType<{ className?: string }>;
  /** 0..1; shown as a bar while between 0 and 0.95. */
  progress?: number;
  onClick?: () => void;
  /** Top-left overlay (format badge). */
  badge?: React.ReactNode;
  /** Top-right overlay (menu button); sits outside the main button. */
  corner?: React.ReactNode;
  /** Shows the play bubble on hover. */
  playable?: boolean;
  className?: string;
  testid?: string;
  /** Extra `data-*` attributes on the card's button, e.g. `{ count: 3 }` → `data-count="3"`. */
  dataset?: Record<string, string | number | undefined>;
}

const EASE_OUT = "ease-[cubic-bezier(0.2,0.9,0.3,1)]";
const FG_75 = "text-[color-mix(in_oklab,var(--color-foreground)_75%,transparent)]";

function ProgressBar({ pct, className, track }: { pct: number; className?: string; track: string }) {
  if (!(pct > 0 && pct < 0.95)) return null;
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

/**
 * Artwork card: art with hover lift, accent glow and play bubble. Its text goes on the art
 * (`text="overlay"`, the default) or under it (`text="below"`); see {@link CardText}.
 */
export function PosterCard({
  title,
  subtitle,
  meta,
  art,
  shape = "poster",
  text = "overlay",
  placeholderIcon,
  progress,
  onClick,
  badge,
  corner,
  playable = true,
  className,
  testid,
  dataset,
}: PosterCardProps) {
  const [failed, setFailed] = React.useState(false);
  const showArt = art && !failed;
  const pct = progress ?? 0;
  const hasDetails = Boolean(subtitle || meta);
  return (
    <div className={cn("group relative min-w-0", className)} data-card-text={text}>
      <button
        type="button"
        onClick={onClick}
        className="block w-full text-left outline-none"
        data-testid={testid}
        {...(dataset && Object.fromEntries(Object.entries(dataset).map(([k, v]) => [`data-${k}`, v])))}
      >
        <div
          className={cn(
            "relative overflow-hidden rounded-xl bg-zinc-900 shadow-lg shadow-black/40 ring-1 ring-white/5 transition duration-300",
            "group-hover:-translate-y-1 group-hover:shadow-[0_18px_40px_-12px_color-mix(in_oklab,var(--accent)_45%,transparent)] group-hover:ring-tint-500/50",
            "group-focus-within:ring-2 group-focus-within:ring-ring",
            ASPECT[shape],
          )}
        >
          {showArt ? (
            <img src={art} alt="" loading="lazy" onError={() => setFailed(true)} className="h-full w-full object-cover transition duration-500 group-hover:scale-105" />
          ) : (
            <ArtPlaceholder seed={title} icon={placeholderIcon} />
          )}
          {playable && onClick && (
            <div className="absolute inset-0 flex items-center justify-center bg-black/25 opacity-0 transition-opacity duration-300 group-hover:opacity-100">
              <span className="flex h-11 w-11 translate-y-2 items-center justify-center rounded-full bg-primary text-primary-foreground shadow-xl transition-transform duration-300 group-hover:translate-y-0">
                <Play className="ml-0.5 h-5 w-5 fill-current" />
              </span>
            </div>
          )}
          {text === "overlay" ? (
            // Title and progress on the art, blurred and dimmed behind the text and tapering back to
            // sharp art above it; the details unfold on hover.
            <div className="absolute inset-x-0 bottom-0">
              <ProgressiveBlur direction="up" layers={CARD_BLUR_LAYERS} tint={CARD_SCRIM} className="absolute inset-0" />
              <div className="relative px-2.5 pb-2.5 [text-shadow:0_1px_2px_color-mix(in_oklab,var(--color-background)_60%,transparent)]" style={{ paddingTop: EDGE_BLUR.fade }}>
                <div className="truncate text-sm font-medium leading-snug text-foreground">{title}</div>
                {hasDetails && (
                  <HoverReveal>
                    <DetailsRow subtitle={subtitle} meta={meta} className={cn("pt-0.5", FG_75)} />
                  </HoverReveal>
                )}
                <ProgressBar pct={pct} className="mt-1.5" track="bg-[color-mix(in_oklab,var(--color-foreground)_20%,transparent)]" />
              </div>
            </div>
          ) : (
            <ProgressBar pct={pct} className="absolute inset-x-2 bottom-2" track="bg-black/50" />
          )}
        </div>
        {text === "below" && (
          <div className="px-0.5 pt-2">
            <div className="truncate text-sm font-medium">{title}</div>
            {hasDetails && <DetailsRow subtitle={subtitle} meta={meta} className="mt-0.5 text-muted-foreground" />}
          </div>
        )}
      </button>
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
              <button type="button" aria-label="Scroll left" disabled={edges.start} onClick={() => page(-1)} className="rounded-full p-1.5 text-muted-foreground hover:bg-zinc-800 hover:text-foreground disabled:opacity-30">
                <ChevronLeft className="h-4 w-4" />
              </button>
              <button type="button" aria-label="Scroll right" disabled={edges.end} onClick={() => page(1)} className="rounded-full p-1.5 text-muted-foreground hover:bg-zinc-800 hover:text-foreground disabled:opacity-30">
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
          "-mx-3 flex snap-x gap-3 overflow-x-auto scroll-px-3 px-3 pb-3 pt-1 [scrollbar-width:none] md:-mx-1 md:gap-4 md:px-1 [&::-webkit-scrollbar]:hidden",
          "[&>*]:shrink-0 [&>*]:snap-start",
        )}
      >
        {React.Children.map(children, (child) => (child ? <div className={itemClassName}>{child}</div> : null))}
      </div>
    </section>
  );
}

const GRID: Record<Shape, string> = {
  poster: "grid-cols-3 sm:grid-cols-4 md:grid-cols-5 lg:grid-cols-6",
  square: "grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5",
  wide: "grid-cols-1 sm:grid-cols-2 lg:grid-cols-3",
};

/** Grid of cards. Pass the cards' `text` so rows get room for text below the art when there is some. */
export function MediaGrid({ shape = "poster", text = "overlay", className, ...props }: { shape?: Shape; text?: CardText } & React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("grid gap-3 md:gap-4", text === "below" && "gap-y-5 md:gap-y-6", GRID[shape], className)} {...props} />;
}
