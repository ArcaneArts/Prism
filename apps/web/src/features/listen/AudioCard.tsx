import { BookHeadphones, Disc3, Mic } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { PosterCard } from "@prism/ui";
import { resumeShare } from "../../lib/resume";
import { coverUrl, resumeProgress } from "./audio";

const PLACEHOLDER = { audiobook: BookHeadphones, podcast_episode: Mic } as const;

/** `onPlay` makes the play bubble play while a tap on the card opens the item's page. */
export function AudioCard({ item, onClick, onPlay }: { item: MediaItemSummaryDto; onClick: () => void; onPlay?: () => void }) {
  return (
    <PosterCard
      shape="square"
      title={item.title}
      subtitle={item.author_or_artist ?? undefined}
      meta={item.item_kind === "album" && item.year ? item.year : undefined}
      art={coverUrl(item)}
      placeholderIcon={PLACEHOLDER[item.item_kind as keyof typeof PLACEHOLDER] ?? Disc3}
      progress={resumeProgress(item) ? resumeShare(item) : 0}
      onClick={onClick}
      onPlay={onPlay}
      testid={`audio-card-${item.title}`}
    />
  );
}
