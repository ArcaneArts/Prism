import { useEffect, useState, type ComponentType, type ReactNode } from "react";
import { ArtworkImage, ArtPlaceholder, ProgressiveBlur, accentFromHex, cn, useArtworkAccent } from "@prism/ui";
import { useDetailStore } from "../../lib/detailStore";
import { backdropFits } from "./heroArt";

/** Tint over the blurred side of a backdrop, so the text reads on any still. */
const HERO_TINT = "color-mix(in oklab, color-mix(in oklab, var(--accent) 26%, var(--color-background)) 80%, transparent)";
/** The page slides up under the sticky header, so its art runs behind the header's blur. */
const UNDER_HEADER = "calc(3.5rem + var(--app-inset-top))";

/** Hero art reaches under the desktop sidebar (`--sidebar-w`), so the window has no seam. */
const UNDER_SIDEBAR = "md:-ml-[var(--sidebar-w)]";
/** The hero's text and cover stay in the content column. */
const CONTENT_COLUMN = "md:ml-[var(--sidebar-w)]";

/**
 * The page around a detail hero: tints the app with a chosen color (`color`, a library's or a
 * user's) or else the artwork's (`accentFrom`); with neither, the app's own accent stays. While a
 * detail page shows, the whole window (sidebar, bars, right to the edge) sits on that color
 * (`--detail-bg`, index.css), and the hero melts into it at its foot.
 */
export function DetailFrame({
  accentFrom,
  color,
  children,
  testid,
}: {
  accentFrom: string | null;
  color?: string | null;
  children: ReactNode;
  testid: string;
}) {
  const fromArt = useArtworkAccent(color ? null : accentFrom);
  const chosen = accentFromHex(color);
  const accent = chosen ?? fromArt;
  const setAccent = useDetailStore((s) => s.setAccent);
  const key = accent ? `${accent.color} ${accent.on}` : null;
  // Keyed by value: a chosen color makes a new object each render. Nothing to take a color from
  // (no picture, no color): back to the app's accent.
  useEffect(() => {
    if (accent) setAccent(accent);
    else if (!accentFrom && !color) setAccent(null);
  }, [key, accentFrom, color, setAccent]);
  return (
    <div
      data-testid={testid}
      className="flex min-h-screen flex-col"
      style={{ marginTop: `calc(-1 * ${UNDER_HEADER})` }}
    >
      {children}
    </div>
  );
}

export interface DetailHeroProps {
  /** Small line above the title: "TV Series", "Album". */
  kicker: string;
  title: string;
  /** Wide still. With one the hero is full-bleed art; without, the cover sits sharp over a blur of itself. */
  backdrop?: string | null;
  cover?: string | null;
  /** Up to four covers drawn as a mosaic instead of `cover` (a genre). */
  covers?: string[];
  coverShape?: "poster" | "square" | "circle";
  placeholderIcon?: ComponentType<{ className?: string }>;
  /** Drawn in the cover's frame when there's no cover, instead of a placeholder in a hue of the title. */
  placeholder?: ReactNode;
  /** Under the title (an album's artist). */
  byline?: ReactNode;
  /** Facts joined with dots: year, rating, runtime, genres. Empty entries are skipped. */
  meta?: (ReactNode | null | undefined | false)[];
  actions?: ReactNode;
  overview?: string | null;
  /** "Starring", "Directed by". */
  credits?: { label: string; value: string }[];
}

export function DetailHero(props: DetailHeroProps) {
  // A backdrop that turned out too small, portrait or broken: the cover hero instead.
  const [unfit, setUnfit] = useState<string | null>(null);
  const backdrop = props.backdrop && props.backdrop !== unfit ? props.backdrop : null;
  return backdrop ? (
    <BackdropHero key={backdrop} {...props} backdrop={backdrop} onUnfit={() => setUnfit(backdrop)} />
  ) : (
    <CoverHero {...props} />
  );
}

/**
 * Full-bleed still; the text side blurs and tints it (the left on wide screens, the bottom on
 * phones). The still fades in once it's known to fit (see {@link backdropFits}).
 */
function BackdropHero({ backdrop, onUnfit, ...text }: DetailHeroProps & { backdrop: string; onUnfit: () => void }) {
  const [shown, setShown] = useState(false);
  return (
    <section className={cn("relative isolate flex min-h-[min(82vh,44rem)] items-end overflow-hidden bg-[var(--detail-bg)]", UNDER_SIDEBAR)}>
      <ArtworkImage
        src={backdrop}
        alt=""
        onLoad={(e) => {
          const img = e.currentTarget;
          if (backdropFits(img.naturalWidth, img.naturalHeight, window.innerWidth)) setShown(true);
          else onUnfit();
        }}
        onError={onUnfit}
        className={cn(
          "absolute inset-0 -z-20 h-full w-full object-cover object-[center_25%] transition-opacity duration-500",
          shown ? "opacity-100" : "opacity-0",
        )}
        data-testid="detail-backdrop"
      />
      <ProgressiveBlur direction="right" fade="100%" maxBlur={28} tint={HERO_TINT} className="absolute inset-y-0 left-0 -z-10 hidden w-[70%] md:block" />
      <ProgressiveBlur direction="up" fade="100%" maxBlur={28} tint={HERO_TINT} className="absolute inset-x-0 bottom-0 -z-10 h-[75%] md:hidden" />
      <div className="absolute inset-x-0 bottom-0 -z-10 h-40 bg-gradient-to-b from-transparent to-[var(--detail-bg)]" />
      <div className={cn("w-full px-4 pb-10 md:px-10 md:pb-14", CONTENT_COLUMN)} style={{ paddingTop: `calc(${UNDER_HEADER} + 6rem)` }}>
        <HeroText {...text} />
      </div>
    </section>
  );
}

/** No still: the cover, sharp, over a wide blur of itself. */
function CoverHero({ cover, covers, coverShape = "square", placeholderIcon, placeholder, ...text }: DetailHeroProps) {
  const ambient = cover ?? covers?.[0] ?? null;
  return (
    <section className={cn("relative isolate overflow-hidden bg-[var(--detail-bg)]", UNDER_SIDEBAR)}>
      {ambient && (
        <ArtworkImage src={ambient} alt="" aria-hidden className="absolute inset-0 -z-20 h-full w-full scale-125 object-cover opacity-55 blur-3xl saturate-150" />
      )}
      <div className="absolute inset-0 -z-10 bg-gradient-to-b from-transparent via-[color-mix(in_oklab,var(--detail-bg)_55%,transparent)] to-[var(--detail-bg)]" />
      <div
        className={cn("flex flex-col gap-6 px-4 pb-8 md:flex-row md:items-end md:gap-10 md:px-10 md:pb-12", CONTENT_COLUMN)}
        style={{ paddingTop: `calc(${UNDER_HEADER} + 1.5rem)` }}
      >
        <Cover title={text.title} cover={cover} covers={covers} shape={coverShape} icon={placeholderIcon} placeholder={placeholder} />
        <HeroText {...text} />
      </div>
    </section>
  );
}

function Cover({
  title,
  cover,
  covers,
  shape,
  icon,
  placeholder,
}: {
  title: string;
  cover?: string | null;
  covers?: string[];
  shape: "poster" | "square" | "circle";
  icon?: ComponentType<{ className?: string }>;
  placeholder?: ReactNode;
}) {
  const [failed, setFailed] = useState(false);
  const mosaic = !cover && covers && covers.length >= 4 ? covers.slice(0, 4) : null;
  const single = cover ?? (!mosaic ? covers?.[0] : null) ?? null;
  return (
    <div
      className={cn(
        "relative shrink-0 overflow-hidden bg-muted shadow-2xl shadow-black/50 ring-1 ring-wash/10 prism-rise-in",
        shape === "poster" ? "aspect-[2/3] w-40 md:w-56" : "aspect-square w-48 md:w-64",
        shape === "circle" ? "rounded-full" : "rounded-2xl",
      )}
      data-testid="detail-cover"
    >
      {mosaic ? (
        <div className="grid h-full w-full grid-cols-2 grid-rows-2">
          {mosaic.map((src) => <ArtworkImage key={src} src={src} alt="" className="h-full w-full object-cover" />)}
        </div>
      ) : single && !failed ? (
        <ArtworkImage src={single} alt="" onError={() => setFailed(true)} className="h-full w-full object-cover" />
      ) : (
        (placeholder ?? <ArtPlaceholder seed={title} icon={icon} />)
      )}
    </div>
  );
}

function HeroText({ kicker, title, byline, meta, actions, overview, credits }: DetailHeroProps) {
  const [open, setOpen] = useState(false);
  const facts = (meta ?? []).filter((m): m is Exclude<typeof m, null | undefined | false> => m != null && m !== false && m !== "");
  return (
    <div className="min-w-0 max-w-2xl space-y-3 prism-fade-in [text-shadow:0_1px_12px_color-mix(in_oklab,var(--color-background)_45%,transparent)] md:space-y-4">
      <div className="text-xs font-semibold uppercase tracking-[0.18em] text-tint-200">{kicker}</div>
      <h1 className="text-balance text-4xl font-bold tracking-tight md:text-6xl" data-testid="detail-title">{title}</h1>
      {byline && <div className="text-lg font-medium md:text-xl">{byline}</div>}
      {facts.length > 0 && (
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-[color-mix(in_oklab,var(--color-foreground)_82%,transparent)]" data-testid="detail-meta">
          {facts.map((fact, i) => (
            <span key={i} className="flex items-center gap-2">
              {i > 0 && <span aria-hidden className="text-[color-mix(in_oklab,var(--color-foreground)_40%,transparent)]">·</span>}
              {fact}
            </span>
          ))}
        </div>
      )}
      {actions && <div className="flex flex-wrap items-center gap-3 pt-1">{actions}</div>}
      {overview && (
        <button
          type="button"
          onClick={() => setOpen((o) => !o)}
          aria-expanded={open}
          className={cn(
            "block max-w-xl text-left text-sm leading-relaxed text-[color-mix(in_oklab,var(--color-foreground)_86%,transparent)] md:text-base",
            !open && "line-clamp-4",
          )}
          data-testid="detail-overview"
        >
          {overview}
        </button>
      )}
      {credits?.map((c) => (
        <p key={c.label} className="text-sm">
          <span className="text-[color-mix(in_oklab,var(--color-foreground)_60%,transparent)]">{c.label}: </span>
          {c.value}
        </p>
      ))}
    </div>
  );
}

/** A short rating like "PG-13" in a quiet outline. */
export function RatingChip({ children }: { children: ReactNode }) {
  return <span className="rounded border border-[color-mix(in_oklab,var(--color-foreground)_35%,transparent)] px-1.5 py-px text-xs font-semibold">{children}</span>;
}

/** Loading stand-in while the page's item loads. */
export function HeroSkeleton() {
  return (
    <div style={{ marginTop: `calc(-1 * ${UNDER_HEADER})`, paddingTop: `calc(${UNDER_HEADER} + 6rem)` }} className="space-y-4 px-4 md:px-10" data-testid="detail-loading">
      <div className="h-4 w-24 animate-pulse rounded bg-wash/10" />
      <div className="h-12 w-2/3 max-w-md animate-pulse rounded bg-wash/10" />
      <div className="h-4 w-1/2 max-w-sm animate-pulse rounded bg-wash/10" />
    </div>
  );
}
