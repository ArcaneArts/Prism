import { Play } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { Button, Dialog, List, ListRow } from "@prism/ui";
import { useAudioStore } from "../../lib/audioStore";
import { useItemDetail } from "../../lib/queries";
import { toQueueItem } from "./audio";

/** An audiobook's overview and chapters; a chapter starts playback at its start. */
export function AudiobookDialog({ book, onClose }: { book: MediaItemSummaryDto; onClose: () => void }) {
  const { playQueue } = useAudioStore();
  const detail = useItemDetail(book.id).data;
  const chapters = detail?.chapters ?? [];
  const play = (startPositionMs?: number) => {
    playQueue([{ ...toQueueItem(book), ...(startPositionMs !== undefined && { startPositionMs }) }], 0);
    onClose();
  };
  return (
    <Dialog
      open
      size="lg"
      onClose={onClose}
      title={book.title}
      data-testid="audiobook-dialog"
      footer={
        <Button size="sm" onClick={() => play()} data-testid="play-audiobook-btn">
          <Play className="h-3.5 w-3.5 fill-current" /> Listen
        </Button>
      }
    >
      <p className="text-sm text-muted-foreground">
        {book.author_or_artist ?? "Audiobook"}
        {book.subtitle ? ` · Narrated by ${book.subtitle}` : ""}
      </p>
      {detail?.summary.overview && <p className="text-xs text-muted-foreground">{detail.summary.overview}</p>}
      <List title={`Chapters (${chapters.length})`}>
        {chapters.map((ch) => (
          <ListRow
            key={ch.id}
            className="min-h-11"
            onClick={() => play(ch.start_ms)}
            title={
              <span className="truncate font-normal">
                <span className="mr-2 tabular-nums text-muted-foreground">{ch.chapter_index + 1}</span>
                {ch.title}
              </span>
            }
            trailing={<span className="text-xs text-muted-foreground tabular-nums">{formatDurationMs(ch.start_ms)}</span>}
          />
        ))}
      </List>
    </Dialog>
  );
}
