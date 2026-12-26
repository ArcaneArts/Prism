import { AlertTriangle, BookOpen, FileText, Library, X } from "lucide-react";
import type { BookshelfDto, MediaItemSummaryDto } from "@prism/api-client";
import { Badge, IconButton, Menu, MenuItem, PosterCard } from "@prism/ui";
import { runAction } from "../../lib/queries";
import { resumeShare } from "../../lib/resume";
import { TitleMenu } from "../detail/edit/TitleMenu";
import { prismClient } from "../../lib/store";
import { bookFormat, coverUrl, useRefreshShelves } from "./read";

/**
 * A book cover with its title and author below (docs/CARD_TEXT.md: for books the words matter as
 * much as the cover, and covers are often missing or typographic). Poster shape, since book covers
 * are portrait. The corner holds the title menu (Edit details, Fix match) for the main profile and,
 * with `shelves`, the add-to-shelf menu, or the remove button while a shelf is open.
 */
export function BookCard({
  book,
  onOpen,
  shelves,
  activeShelfId,
}: {
  book: MediaItemSummaryDto;
  onOpen: () => void;
  shelves?: BookshelfDto[];
  activeShelfId?: string | null;
}) {
  const fmt = bookFormat(book);
  const pct = book.progress ? Math.round(book.progress.percent_complete * 100) : 0;
  return (
    <PosterCard
      shape="poster"
      title={book.title}
      subtitle={book.author_or_artist ?? fmt}
      meta={pct > 0 ? `${pct}%` : undefined}
      art={coverUrl(book)}
      placeholderIcon={fmt === "PDF" ? FileText : BookOpen}
      progress={resumeShare(book)}
      onClick={onOpen}
      badge={
        <div className="flex gap-1">
          <Badge variant="secondary" className="text-[10px]">
            {fmt}
          </Badge>
          {book.has_drm && (
            <Badge variant="destructive" className="text-[10px]">
              <AlertTriangle className="mr-0.5 h-2.5 w-2.5" />
              DRM
            </Badge>
          )}
        </div>
      }
      corner={
        <div className="flex gap-1">
          <TitleMenu item={book} variant="card" />
          {shelves && <ShelfControl book={book} shelves={shelves} activeShelfId={activeShelfId ?? null} />}
        </div>
      }
      testid={`book-card-${book.title}`}
    />
  );
}

function ShelfControl({ book, shelves, activeShelfId }: { book: MediaItemSummaryDto; shelves: BookshelfDto[]; activeShelfId: string | null }) {
  const refresh = useRefreshShelves();
  if (activeShelfId) {
    return (
      <IconButton
        icon={X}
        label="Remove from shelf"
        variant="secondary"
        className="h-7 w-7"
        onClick={() => void runAction(() => prismClient.removeFromBookshelf(activeShelfId, book.id), { onSuccess: refresh })}
        data-testid={`shelf-remove-${book.title}`}
      />
    );
  }
  return (
    <Menu
      align="end"
      width={192}
      trigger={(props) => (
        <IconButton {...props} icon={Library} label="Add to shelf" variant="secondary" className="h-7 w-7" data-testid={`shelf-menu-${book.title}`} />
      )}
    >
      {shelves.length === 0 && <p className="px-3 py-2 text-xs text-muted-foreground">No shelves yet</p>}
      {shelves.map((s) => (
        <MenuItem
          key={s.id}
          icon={Library}
          onSelect={() => void runAction(() => prismClient.addToBookshelf(s.id, book.id), { onSuccess: refresh })}
          data-testid={`shelf-option-${s.name}`}
        >
          {s.name}
        </MenuItem>
      ))}
    </Menu>
  );
}
