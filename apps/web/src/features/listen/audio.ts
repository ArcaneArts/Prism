import type { ListenItemKind, MediaItemSummaryDto } from "@prism/api-client";
import type { AudioQueueItem } from "@prism/player";
import { useAudioStore } from "../../lib/audioStore";
import { LONG_PAGE } from "../../lib/queries";
import { resumeAtMs } from "../../lib/resume";
import { prismClient } from "../../lib/store";

/** Starting a title from the catalog resumes long-form media. Songs and albums start at zero. */
export function resumeProgress(item: MediaItemSummaryDto) {
  return item.item_kind === "track" || item.item_kind === "album" ? undefined : item.progress;
}

export function toQueueItem(item: MediaItemSummaryDto): AudioQueueItem {
  return {
    id: item.id,
    title: item.title,
    subtitle: item.subtitle,
    authorOrArtist: item.author_or_artist,
    itemKind: item.item_kind,
    posterArtifactId: item.poster_artifact_id,
    durationMs: item.duration_ms,
    startPositionMs: resumeProgress(item) ? resumeAtMs(item) : 0,
  };
}

/** A queue entry that starts from the top (playlists always play from the start). */
export function toQueueItemFromStart(item: MediaItemSummaryDto): AudioQueueItem {
  return { ...toQueueItem(item), startPositionMs: 0 };
}

/** Absolute URL of an item's cover, or null when it has none. */
export function coverUrl(item: { poster_artifact_id?: string | null }): string | null {
  return item.poster_artifact_id ? prismClient.absoluteUrl(`/api/v1/artifacts/${item.poster_artifact_id}`) : null;
}

/** Plays items from `index`; `shuffle` turns shuffle on and starts on a random one. */
export function playAll(items: MediaItemSummaryDto[], index = 0, shuffle = false) {
  if (items.length === 0) return;
  const store = useAudioStore.getState();
  if (shuffle && !store.shuffle) store.toggleShuffle();
  store.playQueue(items.map(toQueueItem), shuffle ? Math.floor(Math.random() * items.length) : index);
}

/**
 * Plays a list that loads in pages, from `index`. The rows loaded so far start at once; up to a
 * thousand after them join the queue when they arrive.
 */
export function playListed(
  { kind, libraryId, genre, items, hasMore }: { kind: ListenItemKind; libraryId: string | null; genre?: string; items: MediaItemSummaryDto[]; hasMore: boolean },
  index = 0,
  shuffle = false,
) {
  playAll(items, index, shuffle);
  if (!hasMore) return;
  const [started] = useAudioStore.getState().queue;
  const rest = prismClient.listListenItems(kind, { libraryId: libraryId ?? undefined, genre, offset: items.length, limit: LONG_PAGE });
  // Without them, the loaded rows still play.
  void rest.catch(() => []).then((more) => {
    const { queue } = useAudioStore.getState();
    // Something else was started meanwhile.
    if (queue[0] !== started) return;
    const queued = new Set(queue.map((entry) => entry.id));
    useAudioStore.setState({ queue: [...queue, ...more.filter((item) => !queued.has(item.id)).map(toQueueItem)] });
  });
}

/** Plays an album (or any parent) from its first child, fetching the children first. */
export async function playChildrenOf(id: string) {
  playAll(await prismClient.getItemChildren(id));
}
