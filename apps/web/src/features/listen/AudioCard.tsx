import { BookHeadphones, Disc3, Mic } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { PosterCard } from "@prism/ui";
import { coverUrl } from "./audio";

const PLACEHOLDER = { audiobook: BookHeadphones, podcast_episode: Mic } as const;

/**
 * Album, audiobook or podcast cover. Text sits below the art (docs/CARD_TEXT.md): the artist or
 * author matters as much as the cover. Square, since audio covers are square.
 */
export function AudioCard({ item, onClick }: { item: MediaItemSummaryDto; onClick: () => void }) {
  return (
    <PosterCard
      text="below"
      shape="square"
      title={item.title}
      subtitle={item.author_or_artist ?? undefined}
      meta={item.item_kind === "album" && item.year ? item.year : undefined}
      art={coverUrl(item)}
      placeholderIcon={PLACEHOLDER[item.item_kind as keyof typeof PLACEHOLDER] ?? Disc3}
      progress={item.progress?.percent_complete}
      onClick={onClick}
      testid={`audio-card-${item.title}`}
    />
  );
}
