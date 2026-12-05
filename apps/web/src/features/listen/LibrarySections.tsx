import { BookHeadphones, ListOrdered, Mic, Play } from "lucide-react";
import type { ListenHomeResponse, MediaItemSummaryDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Badge, EmptyState, List, ListAvatarButton, ListRow, MediaGrid, Rail } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { toQueueItem } from "./audio";
import { AudioCard } from "./AudioCard";

/**
 * In-progress audiobooks or podcast episodes (`kind`); a tap resumes playback. Music has none:
 * its "pick up where you left off" is the recent playlists shelf.
 */
export function ContinueListening({ items, kind }: { items: MediaItemSummaryDto[]; kind: "audiobook" | "podcast_episode" }) {
  const { playQueue } = useAudioStore();
  items = items.filter((i) => i.item_kind === kind);
  if (items.length === 0) return null;
  return (
    <Rail title="Continue listening" itemClassName="w-36 sm:w-44">
      {items.map((item) => (
        <AudioCard key={item.id} item={item} onClick={() => playQueue([toQueueItem(item)], 0)} />
      ))}
    </Rail>
  );
}

export function AudiobooksSection({ home, onOpen }: { home: ListenHomeResponse; onOpen: (book: MediaItemSummaryDto) => void }) {
  if (home.recent_audiobooks.length === 0) return <EmptyState icon={BookHeadphones} title="No audiobooks yet" />;
  return (
    <MediaGrid shape="square" className="prism-stagger">
      {home.recent_audiobooks.map((book) => (
        <AudioCard key={book.id} item={book} onClick={() => onOpen(book)} />
      ))}
    </MediaGrid>
  );
}

/** Podcast episodes share their show's art, so they are rows, not cards (docs/CARD_TEXT.md). */
export function PodcastsSection({ home }: { home: ListenHomeResponse }) {
  const { playQueue } = useAudioStore();
  const episodes = home.recent_audio_podcasts;
  if (episodes.length === 0) return <EmptyState icon={Mic} title="No podcasts yet" />;
  return (
    <List className="prism-stagger">
      {episodes.map((ep, idx) => (
        <ListRow
          key={ep.id}
          leading={
            <ListAvatarButton
              icon={Play}
              label={`Play ${ep.title}`}
              onClick={() => playQueue(episodes.map(toQueueItem), idx)}
              data-testid={`play-podcast-${idx}`}
            />
          }
          title={<span className="truncate">{ep.title}</span>}
          detail={ep.author_or_artist ?? "Podcast"}
          trailing={ep.duration_ms ? <span className="text-xs text-muted-foreground tabular-nums">{formatDurationMs(ep.duration_ms)}</span> : undefined}
        />
      ))}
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
