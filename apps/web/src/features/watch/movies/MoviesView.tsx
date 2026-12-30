import { useState, type ReactNode } from "react";
import { ArrowDownWideNarrow, ArrowUpNarrowWide, Clapperboard, SearchX, SlidersHorizontal } from "lucide-react";
import type { MediaItemSummaryDto, MovieBrowseParams } from "@prism/api-client";
import { Button, Dialog, EmptyState, IconButton, type PosterCardProps, Select, Skeleton, cn } from "@prism/ui";
import { MorePages } from "../../../components/MorePages";
import { useMovies } from "../../../lib/queries";
import { useViewerPref } from "../../../lib/viewerPrefs";
import { artUrl } from "../../detail/parts";
import { CatalogError } from "../CatalogError";
import { Grid } from "../shelves";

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
 * Watch > Movies. The collection opens on its artwork grid. Sort and filters are remembered for
 * each viewer, and the server loads another page as the grid reaches it.
 */
export function MoviesView({ libraryId, card }: {
  libraryId?: string;
  card: (item: MediaItemSummaryDto, gridArt: PosterCardProps["gridArt"]) => ReactNode;
}) {
  const [prefs, setPrefs] = useViewerPref<MoviePrefs>("movies", DEFAULTS);
  const [filterOpen, setFilterOpen] = useState(false);
  const set = (patch: Partial<MoviePrefs>) => setPrefs({ ...prefs, ...patch });
  const filtered = prefs.unwatched || prefs.genre !== null || prefs.decade !== null;
  const q = useMovies({ sort: prefs.sort, order: prefs.order, unwatched: prefs.unwatched, genre: prefs.genre, decade: prefs.decade, libraryId });
  const pages = q.data?.pages ?? [];
  const cards: ReactNode[] = [];
  for (const page of pages) {
    for (const item of page.items) {
      const preview = item.poster_artifact_id ? page.poster_previews?.[item.poster_artifact_id] : undefined;
      cards.push(card(item, {
        thumbnail: artUrl(preview?.thumbnail_artifact_id) ?? undefined,
        previewJpeg: preview?.preview_jpeg,
        eager: cards.length < 12,
      }));
    }
  }
  const first = pages[0];
  const genres = first?.genres ?? (prefs.genre ? [prefs.genre] : []);
  const decades = first?.decades ?? (prefs.decade ? [prefs.decade] : []);
  const hasGenreFilter = genres.length > 0;
  const hasDecadeFilter = decades.length > 0;
  const filterCount = Number(prefs.unwatched) + Number(prefs.genre !== null) + Number(prefs.decade !== null);

  if (first && first.total === 0 && !filtered) {
    return <EmptyState icon={Clapperboard} title="No movies" />;
  }
  const sort = SORTS.find((s) => s.id === prefs.sort) ?? SORTS[0]!;

  const filterControls = (
    <>
      <Pill on={prefs.unwatched} onClick={() => set({ unwatched: !prefs.unwatched })} testid="movies-unwatched">
        Unwatched
      </Pill>
      {hasGenreFilter && (
        <Select
          compact
          className="min-w-0 w-auto max-w-full"
          aria-label="Genre"
          value={prefs.genre ?? ""}
          onChange={(e) => set({ genre: e.target.value || null })}
          data-testid="movies-genre"
        >
          <option value="">All genres</option>
          {genres.map((g) => (
            <option key={g} value={g}>
              {g}
            </option>
          ))}
        </Select>
      )}
      {hasDecadeFilter && (
        <Select
          compact
          className="min-w-0 w-auto max-w-full"
          aria-label="Decade"
          value={prefs.decade ?? ""}
          onChange={(e) => set({ decade: e.target.value ? Number(e.target.value) : null })}
          data-testid="movies-decade"
        >
          <option value="">Any year</option>
          {decades.map((d) => (
            <option key={d} value={d}>
              {d}s
            </option>
          ))}
        </Select>
      )}
    </>
  );

  const sortControl = (
    <div className="flex shrink-0 items-center gap-1">
      <Select
        compact
        className="w-auto max-w-[10rem]"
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
  );

  return (
    <div className="space-y-6" data-testid="movies-view">
      <section className="space-y-4" data-testid="movies-all">
        <div className="flex flex-col gap-3 lg:flex-row lg:items-center lg:gap-4">
          <h2 className="shrink-0 text-lg font-semibold">
            Movies
            {first && (
              <span className="ml-2 text-sm font-normal tabular-nums text-muted-foreground" data-testid="movies-total">
                {first.total.toLocaleString()}
              </span>
            )}
          </h2>
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2 lg:justify-end" data-testid="movies-filters">
            <div className="flex min-w-0 items-center gap-2 sm:hidden">
              <Button
                type="button"
                size="sm"
                variant={filterCount > 0 ? "secondary" : "outline"}
                onClick={() => setFilterOpen(true)}
                aria-label={filterCount > 0 ? `${filterCount} movie filters active` : "Open movie filters"}
                data-testid="movies-filter-open"
              >
                <SlidersHorizontal className="h-3.5 w-3.5" />
                Filters{filterCount > 0 ? ` (${filterCount})` : ""}
              </Button>
            </div>
            <div className="hidden min-w-0 flex-1 flex-wrap items-center gap-2 sm:flex lg:justify-end">{filterControls}</div>
            {sortControl}
          </div>
        </div>

        <Dialog
          open={filterOpen}
          onClose={() => setFilterOpen(false)}
          title="Movie filters"
          data-testid="movies-filter-flyout"
          footer={
            <div className="flex w-full items-center justify-between gap-2">
              <Button
                type="button"
                size="sm"
                variant="ghost"
                disabled={filterCount === 0}
                onClick={() => set({ unwatched: false, genre: null, decade: null })}
                data-testid="movies-filter-clear"
              >
                Clear filters
              </Button>
              <Button type="button" size="sm" onClick={() => setFilterOpen(false)} data-testid="movies-filter-done">
                Done
              </Button>
            </div>
          }
        >
          <div className="space-y-4">
            <Pill on={prefs.unwatched} onClick={() => set({ unwatched: !prefs.unwatched })} testid="movies-unwatched-mobile">
              Unwatched
            </Pill>
            {hasGenreFilter && (
              <label className="flex items-center justify-between gap-4 text-sm">
                <span>Genre</span>
                <Select
                  compact
                  className="w-auto max-w-[12rem]"
                  aria-label="Genre"
                  value={prefs.genre ?? ""}
                  onChange={(e) => set({ genre: e.target.value || null })}
                  data-testid="movies-genre-mobile"
                >
                  <option value="">All genres</option>
                  {genres.map((g) => (
                    <option key={g} value={g}>
                      {g}
                    </option>
                  ))}
                </Select>
              </label>
            )}
            {hasDecadeFilter && (
              <label className="flex items-center justify-between gap-4 text-sm">
                <span>Year</span>
                <Select
                  compact
                  className="w-auto max-w-[12rem]"
                  aria-label="Decade"
                  value={prefs.decade ?? ""}
                  onChange={(e) => set({ decade: e.target.value ? Number(e.target.value) : null })}
                  data-testid="movies-decade-mobile"
                >
                  <option value="">Any year</option>
                  {decades.map((d) => (
                    <option key={d} value={d}>
                      {d}s
                    </option>
                  ))}
                </Select>
              </label>
            )}
          </div>
        </Dialog>

        {!first && q.isError ? (
          <CatalogError title="Couldn’t load movies" error={q.error} retry={() => void q.refetch()} />
        ) : !first ? (
          <div className="grid grid-cols-3 gap-3 sm:grid-cols-4 md:grid-cols-5 md:gap-4 lg:grid-cols-6">
            {Array.from({ length: 12 }, (_, i) => (
              <Skeleton key={i} className="aspect-[2/3] rounded-xl" />
            ))}
          </div>
        ) : cards.length === 0 ? (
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
            <Grid testid="movies-grid">
              {cards}
              <MorePages list={q} />
            </Grid>
          </div>
        )}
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
