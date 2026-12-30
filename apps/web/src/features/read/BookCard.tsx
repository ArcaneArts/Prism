import { useState } from "react";
import { AlertTriangle, BookOpen, FileText, Library, Plus, X } from "lucide-react";
import type { BookshelfDto, MediaItemSummaryDto } from "@prism/api-client";
import { Badge, MenuItem, MenuLabel, PosterCard } from "@prism/ui";
import { runAction, useBookshelves } from "../../lib/queries";
import { resumeShare } from "../../lib/resume";
import { prismClient } from "../../lib/store";
import { TitleMenu } from "../detail/edit/TitleMenu";
import { NewShelfDialog } from "./ShelfDialogs";
import { bookFormat, coverUrl, useRefreshShelves } from "./read";

interface BookCardProps {
  book: MediaItemSummaryDto;
  onOpen: () => void;
  shelves?: BookshelfDto[];
  activeShelfId?: string | null;
}

export function BookCard({ book, onOpen, shelves, activeShelfId }: BookCardProps) {
  const fmt = bookFormat(book);
  const pct = book.progress ? Math.round(book.progress.percent_complete * 100) : 0;
  const author = book.author_or_artist?.trim();
  return (
    <PosterCard
      shape="poster"
      // On narrow covers, reserve room above the byline and progress for the More button.
      className="@container @max-[7rem]:[&_[class*=line-clamp-]]:line-clamp-2"
      title={book.title}
      subtitle={
        <>
          {author && <span className="block truncate max-sm:leading-3">{author}</span>}
          <span className="flex gap-1 text-[11px] max-sm:leading-3">
            <span>{fmt}</span>
            {pct > 0 && <span>{pct}%</span>}
          </span>
        </>
      }
      art={coverUrl(book)}
      placeholderIcon={fmt === "PDF" ? FileText : BookOpen}
      playable={false}
      progress={resumeShare(book)}
      onClick={onOpen}
      badge={
        book.has_drm && (
          <Badge variant="destructive" className="-ml-1 bg-destructive px-1 text-[10px] text-destructive-foreground">
            <AlertTriangle className="mr-0.5 hidden size-3 sm:block" />
            DRM
          </Badge>
        )
      }
      corner={<BookMenu book={book} shelves={shelves} activeShelfId={activeShelfId} />}
      testid={`book-card-${book.title}`}
    />
  );
}

function BookMenu({ book, shelves, activeShelfId }: Omit<BookCardProps, "onOpen">) {
  const [creating, setCreating] = useState(false);
  const refresh = useRefreshShelves();
  const add = (shelf: BookshelfDto) => {
    setCreating(false);
    void runAction(() => prismClient.addToBookshelf(shelf.id, book.id), { onSuccess: refresh });
  };
  const actions = { add, create: () => setCreating(true) };
  return (
    <>
      <TitleMenu item={book} variant="card">
        {activeShelfId ? (
          <MenuItem
            autoFocus
            icon={X}
            onSelect={() => void runAction(() => prismClient.removeFromBookshelf(activeShelfId, book.id), { onSuccess: refresh })}
            data-testid={`shelf-remove-${book.title}`}
          >
            Remove from shelf
          </MenuItem>
        ) : shelves ? (
          <ShelfOptions shelves={shelves} {...actions} />
        ) : (
          <ReadingShelves {...actions} />
        )}
      </TitleMenu>
      {creating && <NewShelfDialog onClose={() => setCreating(false)} onCreated={add} />}
    </>
  );
}

interface ShelfActions {
  add: (shelf: BookshelfDto) => void;
  create: () => void;
}

// Currently reading cards don't receive the shelf list. Subscribe only while their menu is open.
function ReadingShelves(props: ShelfActions) {
  const shelves = useBookshelves();
  return <ShelfOptions {...props} shelves={shelves.data ?? []} />;
}

function ShelfOptions({ shelves, add, create }: ShelfActions & { shelves: BookshelfDto[] }) {
  if (!shelves.length) return <MenuItem autoFocus icon={Plus} onSelect={create}>Add to new shelf</MenuItem>;
  return (
    <>
      <MenuLabel>Add to shelf</MenuLabel>
      {shelves.map((shelf, index) => (
        <MenuItem
          key={shelf.id}
          autoFocus={index === 0}
          icon={Library}
          aria-label={`Add to shelf ${shelf.name}`}
          onSelect={() => add(shelf)}
          data-testid={`shelf-option-${shelf.name}`}
        >
          {shelf.name}
        </MenuItem>
      ))}
    </>
  );
}
