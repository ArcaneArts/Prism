import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, BookOpen, FileText } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { Badge, Button, Card } from "@prism/ui";
import { prismClient } from "../lib/store";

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

  const visibleBooks = (() => {
    if (!home) return [];
    if (filter === "epub") return home.recent_epubs;
    if (filter === "pdf") return home.recent_pdfs;
    return home.all_books;
  })();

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

      {/* Currently Reading Shelf */}
      {home && home.currently_reading.length > 0 && (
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
          {filter === "epub" ? "EPUB Books" : filter === "pdf" ? "PDF Documents" : "Bookshelf"}
        </h2>
        {visibleBooks.length > 0 ? (
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 lg:grid-cols-6 gap-4">
            {visibleBooks.map((book) => (
              <BookCard
                key={book.id}
                book={book}
                cover={coverUrl(book)}
                onClick={() => onOpenBook(book)}
              />
            ))}
          </div>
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
}: {
  book: MediaItemSummaryDto;
  cover: string | null;
  onClick: () => void;
}) {
  const pct = book.progress ? Math.round(book.progress.percent_complete * 100) : 0;
  const fmt = (book.ebook_format ?? "epub").toUpperCase();
  return (
    <button
      type="button"
      onClick={onClick}
      className="group text-left rounded-xl overflow-hidden border border-zinc-800/80 bg-zinc-950 hover:border-violet-500/60 transition-all"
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
  );
}
