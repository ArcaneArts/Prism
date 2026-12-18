import { useEffect, useRef, type ReactNode } from "react";
import { ArrowDownWideNarrow, ArrowUpNarrowWide, Clapperboard, SearchX } from "lucide-react";
import type { MediaItemSummaryDto, MovieBrowseParams } from "@prism/api-client";
import { Button, EmptyState, IconButton, Select, Skeleton, cn } from "@prism/ui";
import { useMovies } from "../../../lib/queries";
import { useViewerPref } from "../../../lib/viewerPrefs";
import { Grid, Row } from "../shelves";

type Sort = NonNullable<MovieBrowseParams["sort"]>;

interface MoviePrefs {
  sort: Sort;
  order: "asc" | "desc";
  unwatched: boolean;
  genre: string | null;
  decade: number | null;
}

const SORTS: { id: Sort; label: string; asc: string; desc: string }[] = [
  { id: "title", label: "Title", asc: "A to Z", desc: "Z to A" },
  { id: "year", label: "Year", asc: "Oldest first", desc: "Newest first" },
  { id: "added", label: "Date added", asc: "Oldest first", desc: "Newest first" },
  { id: "rating", label: "Rating", asc: "Lowest first", desc: "Highest first" },
  { id: "runtime", label: "Runtime", asc: "Shortest first", desc: "Longest first" },
];
/** Titles read A-Z; everything else is most useful newest, best or longest first. */
const defaultOrder = (sort: Sort) => (sort === "title" ? "asc" : "desc");
const DEFAULTS: MoviePrefs = { sort: "title", order: "asc", unwatched: false, genre: null, decade: null };

/**
 * Watch > Movies: what to pick up and what's new while nothing is filtered, then every movie,
 * sorted and filtered on the server and loaded a page at a time as the grid scrolls. The sort and
 * filters are remembered for each viewer.
 */
export function MoviesView({
  libraryId,
  continueWatching,
  recent,
  collections,
  card,
}: {
  libraryId?: string;
  continueWatching: MediaItemSummaryDto[];
  recent: MediaItemSummaryDto[];
  /** The Collections rail. */
  collections: ReactNode;
  /** A movie's card; rail copies get their own test ids so the grid's stay unique. */
  card: (item: MediaItemSummaryDto, where?: "rail") => ReactNode;
}) {
  const [prefs, setPrefs] = useViewerPref<MoviePrefs>("movies", DEFAULTS);
  const set = (patch: Partial<MoviePrefs>) => setPrefs({ ...prefs, ...patch });
  const filtered = prefs.unwatched || prefs.genre !== null || prefs.decade !== null;
  const q = useMovies({ sort: prefs.sort, order: prefs.order, unwatched: prefs.unwatched, genre: prefs.genre, decade: prefs.decade, libraryId });
  const pages = q.data?.pages ?? [];
  const items = pages.flatMap((p) => p.items);
  const first = pages[0];
  const sentinel = useRef<HTMLDivElement>(null);

  // The next page loads well before the grid's end comes into view.
  const { hasNextPage, isFetchingNextPage, fetchNextPage } = q;
  useEffect(() => {
    const el = sentinel.current;
    if (!el || !hasNextPage) return;
    const io = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting) && !isFetchingNextPage) void fetchNextPage();
    }, { rootMargin: "1500px 0px" });
    io.observe(el);
    return () => io.disconnect();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage, items.length]);

  if (first && first.total === 0 && !filtered) {
    return <EmptyState icon={Clapperboard} title="No movies" />;
  }
  const sort = SORTS.find((s) => s.id === prefs.sort) ?? SORTS[0]!;
  const inProgress = continueWatching.filter((i) => i.item_kind === "movie");

  return (
    <div className="space-y-8" data-testid="movies-view">
      {!filtered && (
        <>
          {inProgress.length > 0 && (
            <Row title="Continue watching" testid="movies-continue">
              {inProgress.map((i) => card(i, "rail"))}
            </Row>
          )}
          {recent.length > 0 && (
            <Row title="Recently added" testid="movies-recent">
              {recent.slice(0, 20).map((i) => card(i, "rail"))}
            </Row>
          )}
          {collections}
        </>
      )}

      <section className="space-y-4" data-testid="movies-all">
        {/* The heading has its own line until there's room for every filter beside it. */}
        <div className="flex flex-col gap-3 lg:flex-row lg:items-center lg:gap-4">
          <h2 className="shrink-0 text-lg font-semibold">
            All movies
            {first && (
              <span className="ml-2 text-sm font-normal tabular-nums text-muted-foreground" data-testid="movies-total">
                {first.total.toLocaleString()}
              </span>
            )}
          </h2>
          <div className="flex flex-1 flex-wrap items-center gap-2 lg:justify-end" data-testid="movies-filters">
            <Pill on={prefs.unwatched} onClick={() => set({ unwatched: !prefs.unwatched })} testid="movies-unwatched">
              Unwatched
            </Pill>
            <Select
              compact
              className="w-auto"
              aria-label="Genre"
              value={prefs.genre ?? ""}
              onChange={(e) => set({ genre: e.target.value || null })}
              data-testid="movies-genre"
            >
              <option value="">All genres</option>
              {(first?.genres ?? (prefs.genre ? [prefs.genre] : [])).map((g) => (
                <option key={g} value={g}>
                  {g}
                </option>
              ))}
            </Select>
            <Select
              compact
              className="w-auto"
              aria-label="Decade"
              value={prefs.decade ?? ""}
              onChange={(e) => set({ decade: e.target.value ? Number(e.target.value) : null })}
              data-testid="movies-decade"
            >
              <option value="">Any year</option>
              {(first?.decades ?? (prefs.decade ? [prefs.decade] : [])).map((d) => (
                <option key={d} value={d}>
                  {d}s
                </option>
              ))}
            </Select>
            {/* Sort and its direction stay together when the row wraps. */}
            <div className="flex shrink-0 items-center gap-1">
              <Select
                compact
                className="w-auto"
                aria-label="Sort by"
                value={prefs.sort}
                onChange={(e) => {
                  const next = e.target.value as Sort;
                  set({ sort: next, order: defaultOrder(next) });
                }}
                data-testid="movies-sort"
              >
                {SORTS.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.label}
                  </option>
                ))}
              </Select>
              <IconButton
                icon={prefs.order === "asc" ? ArrowUpNarrowWide : ArrowDownWideNarrow}
                label={prefs.order === "asc" ? sort.asc : sort.desc}
                size="sm"
                onClick={() => set({ order: prefs.order === "asc" ? "desc" : "asc" })}
                data-testid="movies-order"
                data-order={prefs.order}
              />
            </div>
          </div>
        </div>

        {!first ? (
          <div className="grid grid-cols-3 gap-3 sm:grid-cols-4 md:grid-cols-5 md:gap-4 lg:grid-cols-6">
            {Array.from({ length: 12 }, (_, i) => (
              <Skeleton key={i} className="aspect-[2/3] rounded-xl" />
            ))}
          </div>
        ) : items.length === 0 ? (
          <EmptyState
            icon={SearchX}
            title="No movies match"
            action={
              <Button size="sm" variant="secondary" onClick={() => set({ unwatched: false, genre: null, decade: null })} data-testid="movies-clear">
                Clear filters
              </Button>
            }
          />
        ) : (
          <div className={cn("transition-opacity", q.isPlaceholderData && "opacity-60")}>
            <Grid testid="movies-grid">{items.map((i) => card(i))}</Grid>
          </div>
        )}
        <div ref={sentinel} aria-hidden />
        {isFetchingNextPage && <p className="text-center text-sm text-muted-foreground">Loading more…</p>}
      </section>
    </div>
  );
}

/** A filter that is on or off. */
function Pill({ on, onClick, testid, children }: { on: boolean; onClick: () => void; testid: string; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-pressed={on}
      onClick={onClick}
      data-testid={testid}
      className={cn(
        "h-8 rounded-full px-3.5 text-xs font-medium transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
        on
          ? "bg-foreground text-background"
          : "bg-[color-mix(in_oklab,var(--color-foreground)_8%,transparent)] text-muted-foreground hover:bg-[color-mix(in_oklab,var(--color-foreground)_14%,transparent)] hover:text-foreground",
      )}
    >
      {children}
    </button>
  );
}
