import { useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, BookOpen, Download, FileText, Library, Plus, Target, Trash2, X } from "lucide-react";
import type { GoalMetric, GoalPeriod, MediaItemSummaryDto } from "@prism/api-client";
import { Badge, Button, Card, Dialog, Field, Input, Select } from "@prism/ui";
import { ActionButton, PageActions } from "./PageActions";
import { EmptyState, LibraryFilter } from "./LibraryFilter";
import { prismClient } from "../lib/store";
import { downloadText } from "../lib/useAnnotations";

type ReadFilter = "all" | "epub" | "pdf";

interface ReadTabProps {
  section: string;
  onOpenBook: (book: MediaItemSummaryDto) => void;
  /** Absent on sub-profiles, which have no Import mode. */
  onGoPending?: () => void;
}

export function ReadTab({ section, onOpenBook, onGoPending }: ReadTabProps) {
  const [filter, setFilter] = useState<ReadFilter>("all");
  const [selectedLibraryId, setSelectedLibraryId] = useState<string | undefined>(undefined);

  const homeQuery = useQuery({
    queryKey: ["read-home", selectedLibraryId],
    queryFn: () => prismClient.getReadHome(selectedLibraryId),
  });

  const home = homeQuery.data;
  const qc = useQueryClient();
  const [shelfId, setShelfId] = useState<string | null>(null);
  const [newShelf, setNewShelf] = useState("");
  const [shelfError, setShelfError] = useState<string | null>(null);
  const [shelfDialog, setShelfDialog] = useState(false);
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
      setShelfDialog(false);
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

  if (section === "progress") {
    return (
      <div className="space-y-4" data-testid="read-tab">
        <div className="grid gap-4 md:grid-cols-2">
          <ReadingGoalsCard />
          <SeriesProgressCard books={home?.all_books ?? []} onOpenBook={onOpenBook} />
        </div>
        <Button
          size="sm"
          variant="outline"
          onClick={async () => downloadText("prism-annotations.md", await prismClient.exportAllAnnotations())}
          data-testid="export-all-annotations-btn"
        >
          <Download className="h-3.5 w-3.5 mr-1" /> Export all notes
        </Button>
      </div>
    );
  }

  return (
    <div className="space-y-6" data-testid="read-tab">
      <PageActions>
        <ActionButton
          icon={Plus}
          label="New shelf"
          variant="outline"
          onClick={() => {
            setShelfError(null);
            setShelfDialog(true);
          }}
          data-testid="new-shelf-open"
        />
      </PageActions>
      <Dialog
        open={shelfDialog}
        onClose={() => setShelfDialog(false)}
        title="New shelf"
        onSubmit={() => {
          if (newShelf.trim()) createShelf.mutate(newShelf.trim());
        }}
        error={shelfError}
        errorTestId="shelf-error"
        footer={
          <Button type="submit" size="sm" disabled={!newShelf.trim() || createShelf.isPending} data-testid="create-shelf-btn">
            Create
          </Button>
        }
      >
        <Field label="Name">
          <Input value={newShelf} onChange={(e) => setNewShelf(e.target.value)} data-testid="new-shelf-name" />
        </Field>
      </Dialog>
      <div className="flex flex-wrap items-center gap-2">
        <div className="flex items-center gap-1.5">
          {(
            [
              { id: "all", label: `All ${home?.all_books.length ?? 0}` },
              { id: "epub", label: `EPUB ${home?.recent_epubs.length ?? 0}` },
              { id: "pdf", label: `PDF ${home?.recent_pdfs.length ?? 0}` },
            ] as const
          ).map((f) => (
            <Button
              key={f.id}
              size="sm"
              variant={filter === f.id ? "default" : "outline"}
              onClick={() => {
                setFilter(f.id);
                setShelfId(null);
              }}
              data-testid={`read-filter-${f.id}`}
            >
              {f.label}
            </Button>
          ))}
        </div>
        <LibraryFilter value={selectedLibraryId} onChange={setSelectedLibraryId} />
        {onGoPending && home && home.pending_count > 0 && (
          <Button size="sm" variant="secondary" onClick={onGoPending}>
            {home.pending_count} pending
          </Button>
        )}
      </div>

      <section className="space-y-2" data-testid="bookshelves">
        <div className="flex flex-wrap items-center gap-1.5">
          <Library className="h-4 w-4 text-muted-foreground" />
          <Button
            size="sm"
            variant={!shelfId ? "secondary" : "ghost"}
            onClick={() => setShelfId(null)}
            data-testid="shelf-chip-all"
          >
            All books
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
        </div>
      </section>

      {!shelfId && filter === "all" && home && home.currently_reading.length > 0 && (
        <section className="space-y-3" data-testid="currently-reading-section">
          <h2 className="text-lg font-semibold">Currently reading</h2>
          <BookGrid>
            {home.currently_reading.map((book) => (
              <BookCard key={book.id} book={book} cover={coverUrl(book)} onClick={() => onOpenBook(book)} />
            ))}
          </BookGrid>
        </section>
      )}

      <section className="space-y-3">
        {!shelfId && filter === "all" && home && home.currently_reading.length > 0 && visibleBooks.length > 0 && (
          <h2 className="text-lg font-semibold">All books</h2>
        )}
        {visibleBooks.length > 0 ? (
          <BookGrid>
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
          </BookGrid>
        ) : shelfId ? (
          <EmptyState icon={Library} title="Empty shelf" testid="shelf-empty" />
        ) : (
          home && <EmptyState icon={BookOpen} title="No books yet" />
        )}
      </section>
    </div>
  );
}

function BookGrid({ children }: { children: ReactNode }) {
  return <div className="grid grid-cols-3 gap-3 sm:grid-cols-4 md:grid-cols-5 md:gap-4 lg:grid-cols-6">{children}</div>;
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
    <div className="relative rounded-xl overflow-hidden border border-zinc-800/80 bg-zinc-950 hover:border-tint-500/60 transition-all">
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
            <div className="h-full bg-tint-500" style={{ width: `${pct}%` }} />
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
            {shelves.length === 0 && <div className="px-2 py-1.5 text-xs text-muted-foreground">No shelves yet</div>}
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
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const refresh = () => void qc.invalidateQueries({ queryKey: ["reading-goals"] });
  return (
    <Card className="p-4 space-y-3" data-testid="reading-goals">
      <div className="flex items-center gap-2 text-sm font-semibold">
        <Target className="h-4 w-4" /> Reading goals
      </div>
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
              <div className="h-full rounded bg-tint-500" style={{ width: `${pct}%` }} />
            </div>
          </div>
        );
      })}
      {goalsQuery.data?.length === 0 && <p className="text-xs text-muted-foreground">No goals yet.</p>}
      <PageActions>
        <ActionButton icon={Target} label="Add goal" onClick={() => setOpen(true)} data-testid="goal-add-btn" />
      </PageActions>
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title="Reading goal"
        onSubmit={async () => {
          setError(null);
          try {
            await prismClient.upsertReadingGoal({ metric, period, target });
            refresh();
            setOpen(false);
          } catch (err) {
            setError(err instanceof Error ? err.message : "Could not save goal");
          }
        }}
        error={error}
        footer={
          <Button size="sm" type="submit" data-testid="goal-save-btn">
            Save goal
          </Button>
        }
      >
        <div className="grid grid-cols-3 gap-3">
          <Field label="Target">
            <Input
              type="number"
              min={1}
              value={target}
              onChange={(e) => setTarget(Math.max(1, Number(e.target.value) || 1))}
              data-testid="goal-target"
            />
          </Field>
          <Field label="Of">
            <Select value={metric} onChange={(e) => setMetric(e.target.value as GoalMetric)} data-testid="goal-metric">
              <option value="books">books</option>
              <option value="pages">pages</option>
              <option value="minutes">minutes</option>
            </Select>
          </Field>
          <Field label="Per">
            <Select value={period} onChange={(e) => setPeriod(e.target.value as GoalPeriod)} data-testid="goal-period">
              <option value="day">day</option>
              <option value="week">week</option>
              <option value="month">month</option>
              <option value="year">year</option>
            </Select>
          </Field>
        </div>
      </Dialog>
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
      {seriesQuery.data?.length === 0 && <p className="text-xs text-muted-foreground">No series yet.</p>}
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
                className="text-xs text-tint-300 hover:underline disabled:opacity-50"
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
