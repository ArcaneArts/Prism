import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, BookOpen, Download, FileText, Library, Plus, Target, Trash2, X } from "lucide-react";
import type { GoalMetric, GoalPeriod, MediaItemSummaryDto } from "@prism/api-client";
import { Badge, Button, Card, Input } from "@prism/ui";
import { prismClient } from "../lib/store";
import { downloadText } from "../lib/useAnnotations";

type ReadFilter = "all" | "epub" | "pdf";

interface ReadTabProps {
  onOpenBook: (book: MediaItemSummaryDto) => void;
  onGoPending: () => void;
}

export function ReadTab({ onOpenBook, onGoPending }: ReadTabProps) {
  const [filter, setFilter] = useState<ReadFilter>("all");
  const [selectedLibraryId, setSelectedLibraryId] = useState<string | undefined>(undefined);

  const libsQuery = useQuery({
    queryKey: ["libraries"],
    queryFn: () => prismClient.getLibraries(),
  });

  const homeQuery = useQuery({
    queryKey: ["read-home", selectedLibraryId],
    queryFn: () => prismClient.getReadHome(selectedLibraryId),
  });

  const home = homeQuery.data;
  const qc = useQueryClient();
  const [shelfId, setShelfId] = useState<string | null>(null);
  const [newShelf, setNewShelf] = useState("");
  const [shelfError, setShelfError] = useState<string | null>(null);
  const shelvesQuery = useQuery({ queryKey: ["bookshelves"], queryFn: () => prismClient.listBookshelves() });
  const shelfQuery = useQuery({
    queryKey: ["bookshelf", shelfId],
    queryFn: () => prismClient.getBookshelf(shelfId!),
    enabled: Boolean(shelfId),
  });
  const refreshShelves = () => {
    void qc.invalidateQueries({ queryKey: ["bookshelves"] });
    void qc.invalidateQueries({ queryKey: ["bookshelf"] });
  };
  const createShelf = useMutation({
    mutationFn: (name: string) => prismClient.createBookshelf(name),
    onSuccess: (shelf) => {
      setNewShelf("");
      setShelfError(null);
      setShelfId(shelf.id);
      refreshShelves();
    },
    onError: (err) => setShelfError(err instanceof Error ? err.message : "Could not create shelf"),
  });

  const visibleBooks = (() => {
    if (shelfId) return shelfQuery.data?.items ?? [];
    if (!home) return [];
    if (filter === "epub") return home.recent_epubs;
    if (filter === "pdf") return home.recent_pdfs;
    return home.all_books;
  })();
  const activeShelf = shelvesQuery.data?.find((s) => s.id === shelfId) ?? null;

  function coverUrl(item: MediaItemSummaryDto): string | null {
    return item.poster_artifact_id
      ? prismClient.absoluteUrl(`/api/v1/artifacts/${item.poster_artifact_id}`)
      : null;
  }

  return (
    <div className="space-y-8 pb-24" data-testid="read-tab">
      {/* Filter & Library Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-1.5">
          {(
            [
              { id: "all", label: `All Books (${home?.all_books.length ?? 0})` },
              { id: "epub", label: `EPUB (${home?.recent_epubs.length ?? 0})` },
              { id: "pdf", label: `PDF (${home?.recent_pdfs.length ?? 0})` },
            ] as const
          ).map((f) => (
            <Button
              key={f.id}
              size="sm"
              variant={filter === f.id ? "default" : "outline"}
              onClick={() => setFilter(f.id)}
              data-testid={`read-filter-${f.id}`}
            >
              {f.label}
            </Button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            size="sm"
            variant={!selectedLibraryId ? "secondary" : "ghost"}
            onClick={() => setSelectedLibraryId(undefined)}
          >
            All Libraries
          </Button>
          {libsQuery.data?.map((lib) => (
            <Button
              key={lib.id}
              size="sm"
              variant={selectedLibraryId === lib.id ? "secondary" : "ghost"}
              onClick={() => setSelectedLibraryId(lib.id)}
            >
              {lib.name}
            </Button>
          ))}
          {home && home.pending_count > 0 && (
            <Button size="sm" variant="outline" onClick={onGoPending}>
              {home.pending_count} Pending
            </Button>
          )}
        </div>
      </div>

      <div className="grid gap-4 md:grid-cols-2">
        <ReadingGoalsCard />
        <SeriesProgressCard books={home?.all_books ?? []} onOpenBook={onOpenBook} />
      </div>

      {/* Bookshelves */}
      <section className="space-y-2" data-testid="bookshelves">
        <div className="flex flex-wrap items-center gap-1.5">
          <Library className="h-4 w-4 text-muted-foreground" />
          <Button
            size="sm"
            variant={!shelfId ? "secondary" : "ghost"}
            onClick={() => setShelfId(null)}
            data-testid="shelf-chip-all"
          >
            Whole library
          </Button>
          {shelvesQuery.data?.map((shelf) => (
            <Button
              key={shelf.id}
              size="sm"
              variant={shelfId === shelf.id ? "secondary" : "ghost"}
              onClick={() => setShelfId(shelf.id)}
              data-testid={`shelf-chip-${shelf.name}`}
              data-count={shelf.item_count}
            >
              {shelf.name} <span className="ml-1 text-xs text-muted-foreground">{shelf.item_count}</span>
            </Button>
          ))}
          <form
            className="flex items-center gap-1"
            onSubmit={(e) => {
              e.preventDefault();
              if (newShelf.trim()) createShelf.mutate(newShelf.trim());
            }}
          >
            <Input
              className="h-8 w-36 text-xs"
              placeholder="New shelf…"
              value={newShelf}
              onChange={(e) => setNewShelf(e.target.value)}
              data-testid="new-shelf-name"
            />
            <Button size="sm" variant="outline" type="submit" data-testid="create-shelf-btn">
              <Plus className="h-3.5 w-3.5" />
            </Button>
          </form>
          {activeShelf && (
            <Button
              size="sm"
              variant="ghost"
              className="text-red-300"
              onClick={async () => {
                await prismClient.deleteBookshelf(activeShelf.id);
                setShelfId(null);
                refreshShelves();
              }}
              data-testid="delete-shelf-btn"
            >
              <Trash2 className="h-3.5 w-3.5 mr-1" /> Delete shelf
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            className="ml-auto"
            onClick={async () => downloadText("prism-annotations.md", await prismClient.exportAllAnnotations())}
            data-testid="export-all-annotations-btn"
          >
            <Download className="h-3.5 w-3.5 mr-1" /> Export all notes
          </Button>
        </div>
        {shelfError && (
          <p className="text-xs text-red-300" data-testid="shelf-error">
            {shelfError}
          </p>
        )}
      </section>

      {/* Currently Reading Shelf */}
      {!shelfId && home && home.currently_reading.length > 0 && (
        <section className="space-y-3" data-testid="currently-reading-section">
          <h2 className="text-lg font-semibold">Currently Reading</h2>
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 lg:grid-cols-6 gap-4">
            {home.currently_reading.map((book) => (
              <BookCard
                key={book.id}
                book={book}
                cover={coverUrl(book)}
                onClick={() => onOpenBook(book)}
              />
            ))}
          </div>
        </section>
      )}

      {/* Main Bookshelf Grid */}
      <section className="space-y-3">
        <h2 className="text-lg font-semibold">
          {activeShelf ? activeShelf.name : filter === "epub" ? "EPUB Books" : filter === "pdf" ? "PDF Documents" : "Bookshelf"}
        </h2>
        {visibleBooks.length > 0 ? (
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 lg:grid-cols-6 gap-4">
            {visibleBooks.map((book) => (
              <BookCard
                key={book.id}
                book={book}
                cover={coverUrl(book)}
                onClick={() => onOpenBook(book)}
                shelves={shelvesQuery.data ?? []}
                activeShelfId={shelfId}
                onShelfChange={refreshShelves}
              />
            ))}
          </div>
        ) : shelfId ? (
          <Card className="p-8 text-center text-sm text-muted-foreground" data-testid="shelf-empty">
            This shelf is empty. Use the shelf button on any book to add it here.
          </Card>
        ) : (
          <Card className="p-10 text-center space-y-2">
            <BookOpen className="h-10 w-10 mx-auto text-muted-foreground" />
            <h3 className="text-base font-semibold">No ebooks in your library yet</h3>
            <p className="text-sm text-muted-foreground max-w-md mx-auto">
              Add a folder containing EPUB or PDF files in Admin, or upload them encrypted to S3 via
              Import All.
            </p>
          </Card>
        )}
      </section>
    </div>
  );
}

function BookCard({
  book,
  cover,
  onClick,
  shelves,
  activeShelfId,
  onShelfChange,
}: {
  book: MediaItemSummaryDto;
  cover: string | null;
  onClick: () => void;
  shelves?: { id: string; name: string }[];
  activeShelfId?: string | null;
  onShelfChange?: () => void;
}) {
  const pct = book.progress ? Math.round(book.progress.percent_complete * 100) : 0;
  const fmt = (book.ebook_format ?? "epub").toUpperCase();
  const [menuOpen, setMenuOpen] = useState(false);
  return (
    <div className="relative rounded-xl overflow-hidden border border-zinc-800/80 bg-zinc-950 hover:border-violet-500/60 transition-all">
    <button
      type="button"
      onClick={onClick}
      className="group block w-full text-left"
      data-testid={`book-card-${book.title}`}
    >
      <div className="aspect-[2/3] w-full bg-zinc-900 relative overflow-hidden flex items-center justify-center">
        {cover ? (
          <img src={cover} alt={book.title} className="h-full w-full object-cover" />
        ) : fmt === "PDF" ? (
          <FileText className="h-10 w-10 text-zinc-700" />
        ) : (
          <BookOpen className="h-10 w-10 text-zinc-700" />
        )}
        <div className="absolute top-2 left-2 flex gap-1">
          <Badge variant="secondary" className="text-[10px]">
            {fmt}
          </Badge>
          {book.has_drm && (
            <Badge variant="destructive" className="text-[10px]">
              <AlertTriangle className="h-2.5 w-2.5 mr-0.5" />
              DRM
            </Badge>
          )}
        </div>
        {pct > 0 && (
          <div className="absolute bottom-0 inset-x-0 h-1.5 bg-zinc-800">
            <div className="h-full bg-violet-500" style={{ width: `${pct}%` }} />
          </div>
        )}
      </div>
      <div className="p-2.5">
        <div className="text-sm font-medium truncate">{book.title}</div>
        <div className="text-xs text-muted-foreground truncate mt-0.5 flex items-center justify-between">
          <span className="truncate">{book.author_or_artist ?? fmt}</span>
          {pct > 0 && <span className="shrink-0 ml-1">{pct}%</span>}
        </div>
      </div>
    </button>
    {shelves && onShelfChange && (
      <div className="absolute top-2 right-2">
        {activeShelfId ? (
          <Button
            size="icon"
            variant="secondary"
            className="h-7 w-7"
            title="Remove from shelf"
            onClick={async () => {
              await prismClient.removeFromBookshelf(activeShelfId, book.id);
              onShelfChange();
            }}
            data-testid={`shelf-remove-${book.title}`}
          >
            <X className="h-3.5 w-3.5" />
          </Button>
        ) : (
          <Button
            size="icon"
            variant="secondary"
            className="h-7 w-7"
            title="Add to shelf"
            onClick={() => setMenuOpen(!menuOpen)}
            data-testid={`shelf-menu-${book.title}`}
          >
            <Library className="h-3.5 w-3.5" />
          </Button>
        )}
        {menuOpen && !activeShelfId && (
          <div className="absolute right-0 mt-1 w-44 rounded-md border border-zinc-700 bg-zinc-900 p-1 shadow-xl z-10">
            {shelves.length === 0 && <div className="px-2 py-1.5 text-xs text-muted-foreground">Create a shelf first</div>}
            {shelves.map((s) => (
              <button
                key={s.id}
                type="button"
                className="block w-full rounded px-2 py-1.5 text-left text-xs hover:bg-zinc-800"
                onClick={async () => {
                  await prismClient.addToBookshelf(s.id, book.id);
                  setMenuOpen(false);
                  onShelfChange();
                }}
                data-testid={`shelf-option-${s.name}`}
              >
                {s.name}
              </button>
            ))}
          </div>
        )}
      </div>
    )}
    </div>
  );
}

const METRIC_LABEL: Record<GoalMetric, string> = { books: "books", pages: "pages", minutes: "minutes" };
const PERIOD_LABEL: Record<GoalPeriod, string> = { day: "today", week: "this week", month: "this month", year: "this year" };

function ReadingGoalsCard() {
  const qc = useQueryClient();
  const goalsQuery = useQuery({ queryKey: ["reading-goals"], queryFn: () => prismClient.listReadingGoals() });
  const [metric, setMetric] = useState<GoalMetric>("books");
  const [period, setPeriod] = useState<GoalPeriod>("year");
  const [target, setTarget] = useState(12);
  const refresh = () => void qc.invalidateQueries({ queryKey: ["reading-goals"] });
  return (
    <Card className="p-4 space-y-3" data-testid="reading-goals">
      <div className="flex items-center gap-2 text-sm font-semibold">
        <Target className="h-4 w-4" /> Reading goals
      </div>
      {goalsQuery.data?.length === 0 && <p className="text-xs text-muted-foreground">No goals yet — set one below.</p>}
      {goalsQuery.data?.map((g) => {
        const pct = Math.min(100, Math.round((g.current / g.target) * 100));
        return (
          <div
            key={g.id}
            className="space-y-1"
            data-testid={`goal-${g.metric}-${g.period}`}
            data-current={g.current}
            data-target={g.target}
          >
            <div className="flex items-center text-xs">
              <span className="flex-1">
                {g.current} / {g.target} {METRIC_LABEL[g.metric]} {PERIOD_LABEL[g.period]}
              </span>
              <button
                type="button"
                className="text-muted-foreground hover:text-red-300"
                onClick={async () => {
                  await prismClient.deleteReadingGoal(g.id);
                  refresh();
                }}
                data-testid={`goal-delete-${g.metric}-${g.period}`}
              >
                <Trash2 className="h-3 w-3" />
              </button>
            </div>
            <div className="h-1.5 rounded bg-zinc-800">
              <div className="h-full rounded bg-violet-500" style={{ width: `${pct}%` }} />
            </div>
          </div>
        );
      })}
      <form
        className="flex flex-wrap items-center gap-1.5 pt-1"
        onSubmit={async (e) => {
          e.preventDefault();
          await prismClient.upsertReadingGoal({ metric, period, target });
          refresh();
        }}
      >
        <Input
          type="number"
          min={1}
          className="h-8 w-20 text-xs"
          value={target}
          onChange={(e) => setTarget(Math.max(1, Number(e.target.value) || 1))}
          data-testid="goal-target"
        />
        <select
          className="rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
          value={metric}
          onChange={(e) => setMetric(e.target.value as GoalMetric)}
          data-testid="goal-metric"
        >
          <option value="books">books</option>
          <option value="pages">pages</option>
          <option value="minutes">minutes</option>
        </select>
        <select
          className="rounded-md border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs"
          value={period}
          onChange={(e) => setPeriod(e.target.value as GoalPeriod)}
          data-testid="goal-period"
        >
          <option value="day">per day</option>
          <option value="week">per week</option>
          <option value="month">per month</option>
          <option value="year">per year</option>
        </select>
        <Button size="sm" type="submit" data-testid="goal-save-btn">
          Set goal
        </Button>
      </form>
    </Card>
  );
}

function SeriesProgressCard({
  books,
  onOpenBook,
}: {
  books: MediaItemSummaryDto[];
  onOpenBook: (book: MediaItemSummaryDto) => void;
}) {
  const seriesQuery = useQuery({ queryKey: ["series-progress"], queryFn: () => prismClient.getSeriesProgress() });
  return (
    <Card className="p-4 space-y-3" data-testid="series-progress">
      <div className="flex items-center gap-2 text-sm font-semibold">
        <BookOpen className="h-4 w-4" /> Series
      </div>
      {seriesQuery.data?.length === 0 && <p className="text-xs text-muted-foreground">No series detected yet.</p>}
      {seriesQuery.data?.map((s) => {
        const next = books.find((b) => b.id === s.next_item_id);
        const pct = Math.round((s.completed_items / Math.max(1, s.total_items)) * 100);
        return (
          <div
            key={`${s.series_name}-${s.kind}`}
            className="space-y-1"
            data-testid={`series-${s.series_name}`}
            data-completed={s.completed_items}
            data-total={s.total_items}
          >
            <div className="flex items-center gap-2 text-xs">
              <span className="font-medium flex-1 truncate">{s.series_name}</span>
              <span className="text-muted-foreground">
                {s.completed_items} of {s.total_items} read
              </span>
            </div>
            <div className="h-1.5 rounded bg-zinc-800">
              <div className="h-full rounded bg-emerald-500" style={{ width: `${pct}%` }} />
            </div>
            {s.next_item_title && (
              <button
                type="button"
                className="text-xs text-violet-300 hover:underline disabled:opacity-50"
                disabled={!next}
                onClick={() => next && onOpenBook(next)}
                data-testid={`series-next-${s.series_name}`}
              >
                Next: {s.next_series_index != null ? `#${s.next_series_index} ` : ""}
                {s.next_item_title}
              </button>
            )}
          </div>
        );
      })}
    </Card>
  );
}
