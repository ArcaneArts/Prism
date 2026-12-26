import { useState } from "react";
import { BookOpen, Library, Plus, Trash2 } from "lucide-react";
import type { BookFormat, BookshelfDto, MediaItemSummaryDto } from "@prism/api-client";
import { ActionButton, Button, EmptyState, MediaGrid, PageActions, Segmented } from "@prism/ui";
import { LibraryFilter } from "../../components/LibraryFilter";
import { MorePages } from "../../components/MorePages";
import { useBooks, useBookshelf, useBookshelves, useReadHome } from "../../lib/queries";
import { BookCard } from "./BookCard";
import { DeleteShelfDialog, NewShelfDialog } from "./ShelfDialogs";

type Format = "all" | BookFormat;

const COMIC_FORMATS = new Set(["cbz", "cbr", "cb7"]);
const isComic = (b: MediaItemSummaryDto) => COMIC_FORMATS.has((b.ebook_format ?? "").toLowerCase());

/**
 * The book library: format filter, shelves, currently reading, then every book (or one shelf),
 * loaded a page at a time as the grid scrolls.
 */
export function LibrarySection({ onOpenBook, onGoPending }: { onOpenBook: (book: MediaItemSummaryDto) => void; onGoPending?: () => void }) {
  const [format, setFormat] = useState<Format>("all");
  const [libraryId, setLibraryId] = useState<string | undefined>(undefined);
  const [shelfId, setShelfId] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"new" | "delete" | null>(null);
  const home = useReadHome(libraryId ?? null).data;
  const shelves = useBookshelves().data ?? [];
  const shelf = useBookshelf(shelfId);
  const activeShelf = shelves.find((s) => s.id === shelfId) ?? null;

  const counts = home?.book_counts;
  const list = useBooks(format === "all" ? null : format, libraryId ?? null, !shelfId);
  // The home's newest books show until the whole list arrives.
  const newest = !home
    ? []
    : format === "epub"
      ? home.recent_epubs
      : format === "pdf"
        ? home.recent_pdfs
        : format === "comic"
          ? home.all_books.filter(isComic)
          : home.all_books;
  const books = shelfId ? shelf.data?.items ?? [] : list.data ?? newest;
  const reading = !shelfId && format === "all" ? home?.currently_reading ?? [] : [];

  return (
    <div className="space-y-6">
      <PageActions>
        {activeShelf && (
          <ActionButton icon={Trash2} label="Delete shelf" variant="outline" onClick={() => setDialog("delete")} data-testid="delete-shelf-btn" />
        )}
        <ActionButton icon={Plus} label="New shelf" variant="outline" onClick={() => setDialog("new")} data-testid="new-shelf-open" />
      </PageActions>

      <div className="flex flex-wrap items-center gap-2">
        <Segmented
          value={format}
          onChange={(f) => {
            setFormat(f);
            setShelfId(null);
          }}
          options={[
            { value: "all", label: `All ${counts?.all ?? 0}`, testid: "read-filter-all" },
            { value: "epub", label: `EPUB ${counts?.epub ?? 0}`, testid: "read-filter-epub" },
            { value: "pdf", label: `PDF ${counts?.pdf ?? 0}`, testid: "read-filter-pdf" },
            ...(counts?.comic ? [{ value: "comic" as const, label: `Comics ${counts.comic}`, testid: "read-filter-comic" }] : []),
          ]}
        />
        <LibraryFilter value={libraryId} onChange={setLibraryId} />
        {onGoPending && home && home.pending_count > 0 && (
          <Button size="sm" variant="secondary" onClick={onGoPending}>
            {home.pending_count} pending
          </Button>
        )}
      </div>

      <ShelfBar shelves={shelves} active={shelfId} onSelect={setShelfId} />

      {reading.length > 0 && (
        <section className="space-y-3" data-testid="currently-reading-section">
          <h2 className="text-lg font-semibold">Currently reading</h2>
          <MediaGrid>
            {reading.map((book) => (
              <BookCard key={book.id} book={book} onOpen={() => onOpenBook(book)} />
            ))}
          </MediaGrid>
        </section>
      )}

      <section className="space-y-3">
        {reading.length > 0 && books.length > 0 && <h2 className="text-lg font-semibold">All books</h2>}
        {books.length > 0 ? (
          <MediaGrid className="prism-stagger" data-testid="books-grid">
            {books.map((book) => (
              <BookCard key={book.id} book={book} onOpen={() => onOpenBook(book)} shelves={shelves} activeShelfId={shelfId} />
            ))}
            {!shelfId && <MorePages list={list} />}
          </MediaGrid>
        ) : shelfId ? (
          <EmptyState icon={Library} title="Empty shelf" testid="shelf-empty" />
        ) : (
          list.data && <EmptyState icon={BookOpen} title="No books yet" />
        )}
      </section>

      {dialog === "new" && (
        <NewShelfDialog
          onClose={() => setDialog(null)}
          onCreated={(s) => {
            setDialog(null);
            setShelfId(s.id);
          }}
        />
      )}
      {dialog === "delete" && activeShelf && (
        <DeleteShelfDialog
          shelf={activeShelf}
          onClose={() => setDialog(null)}
          onDeleted={() => {
            setDialog(null);
            setShelfId(null);
          }}
        />
      )}
    </div>
  );
}

function ShelfBar({ shelves, active, onSelect }: { shelves: BookshelfDto[]; active: string | null; onSelect: (id: string | null) => void }) {
  return (
    <section className="flex flex-wrap items-center gap-1.5" aria-label="Shelves" data-testid="bookshelves">
      <Library className="h-4 w-4 text-muted-foreground" />
      <Button size="sm" variant={!active ? "secondary" : "ghost"} onClick={() => onSelect(null)} data-testid="shelf-chip-all">
        All books
      </Button>
      {shelves.map((shelf) => (
        <Button
          key={shelf.id}
          size="sm"
          variant={active === shelf.id ? "secondary" : "ghost"}
          onClick={() => onSelect(shelf.id)}
          data-testid={`shelf-chip-${shelf.name}`}
          data-count={shelf.item_count}
        >
          {shelf.name} <span className="ml-1 text-xs text-muted-foreground">{shelf.item_count}</span>
        </Button>
      ))}
    </section>
  );
}
