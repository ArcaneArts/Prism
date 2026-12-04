import * as React from "react";
import { ChevronLeft, ChevronRight, Play } from "lucide-react";
import { cn } from "../lib/utils";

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

export interface PosterCardProps {
  title: string;
  subtitle?: React.ReactNode;
  /** Right-aligned next to the subtitle (rating, duration). */
  meta?: React.ReactNode;
  art?: string | null;
  shape?: Shape;
  placeholderIcon?: React.ComponentType<{ className?: string }>;
  /** 0..1; shown as a bar along the bottom of the art while between 0 and 0.95. */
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

/** Artwork-first card: art with hover lift and accent glow, text below without a box. */
export function PosterCard({
  title,
  subtitle,
  meta,
  art,
  shape = "poster",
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
  return (
    <div className={cn("group relative min-w-0", className)}>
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
            <div className="absolute inset-0 flex items-center justify-center bg-gradient-to-t from-black/60 via-black/10 to-transparent opacity-0 transition-opacity duration-300 group-hover:opacity-100">
              <span className="flex h-11 w-11 translate-y-2 items-center justify-center rounded-full bg-primary text-primary-foreground shadow-xl transition-transform duration-300 group-hover:translate-y-0">
                <Play className="ml-0.5 h-5 w-5 fill-current" />
              </span>
            </div>
          )}
          {pct > 0 && pct < 0.95 && (
            <div className="absolute inset-x-2 bottom-2 h-1 overflow-hidden rounded-full bg-black/50">
              <div className="h-full rounded-full bg-primary" style={{ width: `${pct * 100}%` }} />
            </div>
          )}
        </div>
        <div className="px-0.5 pt-2">
          <div className="truncate text-sm font-medium">{title}</div>
          {(subtitle || meta) && (
            <div className="mt-0.5 flex items-center justify-between gap-2 text-xs text-muted-foreground">
              <span className="truncate">{subtitle}</span>
              {meta && <span className="shrink-0">{meta}</span>}
            </div>
          )}
        </div>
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

export function MediaGrid({ shape = "poster", className, ...props }: { shape?: Shape } & React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("grid gap-x-3 gap-y-5 md:gap-x-4", GRID[shape], className)} {...props} />;
}
