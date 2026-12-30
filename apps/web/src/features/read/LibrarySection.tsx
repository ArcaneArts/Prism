import { useState } from "react";
import { BookOpen, Library, Plus, Trash2 } from "lucide-react";
import type { BookFormat, BookshelfDto, MediaItemSummaryDto } from "@prism/api-client";
import { ActionButton, Button, EmptyState, MediaGrid, PageActions, Segmented } from "@prism/ui";
import { LibraryFilter, useLibraryFilter } from "../../components/LibraryFilter";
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
export function LibrarySection({ onOpenBook }: { onOpenBook: (book: MediaItemSummaryDto) => void }) {
  const [selectedFormat, setFormat] = useState<Format>("all");
  const [selectedShelf, setSelectedShelf] = useState<string | null>(null);
  const [dialog, setDialog] = useState<"new" | "delete" | null>(null);
  const shelves = useBookshelves().data ?? [];
  const activeShelf = shelves.find((s) => s.id === selectedShelf);
  const shelfId = activeShelf?.id ?? null;
  const shelf = useBookshelf(shelfId);
  const library = useLibraryFilter(shelfId ? null : "read");
  const libraryId = library.value ?? null;
  const home = useReadHome(libraryId).data;

  // Personal shelves span libraries. Their contents don't change the saved format.
  const counts = shelfId ? undefined : home?.book_counts;
  // A different library may no longer offer the Comics filter.
  const format = selectedFormat === "comic" && counts?.comic === 0 ? "all" : selectedFormat;
  if (format !== selectedFormat) setFormat(format);
  const list = useBooks(format === "all" ? null : format, libraryId, !shelfId);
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

      {!shelfId && (
        <div className="flex flex-wrap items-center gap-2">
          <Segmented<Format>
            value={format}
            onChange={setFormat}
            options={[
              { value: "all", label: `All ${counts?.all ?? 0}`, testid: "read-filter-all" },
              { value: "epub", label: `EPUB ${counts?.epub ?? 0}`, testid: "read-filter-epub" },
              { value: "pdf", label: `PDF ${counts?.pdf ?? 0}`, testid: "read-filter-pdf" },
              ...(counts?.comic || format === "comic" ? [{ value: "comic" as const, label: `Comics ${counts?.comic ?? 0}`, testid: "read-filter-comic" }] : []),
            ]}
          />
          <LibraryFilter {...library} />
        </div>
      )}

      {shelves.length > 0 && <ShelfBar shelves={shelves} active={shelfId} onSelect={setSelectedShelf} />}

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
            setSelectedShelf(s.id);
          }}
        />
      )}
      {dialog === "delete" && activeShelf && (
        <DeleteShelfDialog
          shelf={activeShelf}
          onClose={() => setDialog(null)}
          onDeleted={() => {
            setDialog(null);
            setSelectedShelf(null);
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
