import type { ReactNode } from "react";
import { BookHeadphones, ListOrdered, Mic, Play } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Badge, EmptyState, List, ListAvatarButton, ListRow, MediaGrid, Rail, cn } from "@prism/ui";
import { LONG_LIST } from "../../components/MorePages";
import { useAudioStore } from "../../lib/audioStore";
import { openTitle } from "../../lib/detailStore";
import { toQueueItem } from "./audio";
import { AudioCard } from "./AudioCard";

/**
 * In-progress audiobooks or podcast episodes (`kind`); a tap opens the book or show, the play
 * bubble resumes. Music has none:
 * its "pick up where you left off" is the recent playlists shelf.
 */
export function ContinueListening({ items, kind }: { items: MediaItemSummaryDto[]; kind: "audiobook" | "podcast_episode" }) {
  const { playQueue } = useAudioStore();
  items = items.filter((i) => i.item_kind === kind);
  if (items.length === 0) return null;
  return (
    <Rail title="Continue listening" itemClassName="w-36 sm:w-44">
      {items.map((item) => (
        <AudioCard key={item.id} item={item} onClick={() => openTitle(item)} onPlay={() => playQueue([toQueueItem(item)], 0)} />
      ))}
    </Rail>
  );
}

export function AudiobooksSection({ books, onOpen, more }: { books: MediaItemSummaryDto[]; onOpen: (book: MediaItemSummaryDto) => void; more: ReactNode }) {
  const { playQueue } = useAudioStore();
  if (books.length === 0) return <EmptyState icon={BookHeadphones} title="No audiobooks yet" />;
  return (
    <MediaGrid shape="square" className="prism-stagger">
      {books.map((book) => (
        <AudioCard key={book.id} item={book} onClick={() => onOpen(book)} onPlay={() => playQueue([toQueueItem(book)], 0)} />
      ))}
      {more}
    </MediaGrid>
  );
}

/** Podcast episodes share their show's art, so they are rows, not cards (docs/CARD_TEXT.md). A row opens its podcast's page; its button plays. */
export function PodcastsSection({ episodes, onPlay, more }: { episodes: MediaItemSummaryDto[]; onPlay: (index: number) => void; more: ReactNode }) {
  if (episodes.length === 0) return <EmptyState icon={Mic} title="No podcasts yet" />;
  return (
    <List className={cn("prism-stagger", LONG_LIST)}>
      {episodes.map((ep, idx) => (
        <ListRow
          key={ep.id}
          onClick={() => openTitle(ep)}
          data-testid={`podcast-row-${idx}`}
          leading={
            <ListAvatarButton
              icon={Play}
              label={`Play ${ep.title}`}
              onClick={(e) => {
                e.stopPropagation();
                onPlay(idx);
              }}
              data-testid={`play-podcast-${idx}`}
            />
          }
          title={<span className="truncate">{ep.title}</span>}
          detail={ep.author_or_artist ?? "Podcast"}
          trailing={ep.duration_ms ? <span className="text-xs text-muted-foreground tabular-nums">{formatDurationMs(ep.duration_ms)}</span> : undefined}
        />
      ))}
      {more}
    </List>
  );
}

export function QueueSection() {
  const { queue, currentIndex, selectIndex } = useAudioStore();
  if (queue.length === 0) return <EmptyState icon={ListOrdered} title="Queue is empty" />;
  return (
    <List>
      {queue.map((item, idx) => (
        <ListRow
          key={`${item.id}-${idx}`}
          active={idx === currentIndex}
          onClick={() => selectIndex(idx)}
          aria-current={idx === currentIndex ? "true" : undefined}
          title={
            <span className="truncate">
              <span className="mr-2 tabular-nums text-muted-foreground">{idx === currentIndex ? "▶" : idx + 1}</span>
              {item.title}
            </span>
          }
          detail={item.authorOrArtist || undefined}
          trailing={<Badge variant="outline">{item.itemKind}</Badge>}
        />
      ))}
    </List>
  );
}
