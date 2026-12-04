import type { ChapterDto } from "@prism/api-client";
import { formatDurationMs } from "@prism/player";
import { List, ListRow } from "@prism/ui";

/** The current item's chapters as list tiles; the playing chapter is highlighted. */
export function ChapterList({
  chapters,
  activeId,
  onSeek,
}: {
  chapters: ChapterDto[];
  activeId: string | null;
  onSeek: (ms: number) => void;
}) {
  if (chapters.length === 0) return null;
  return (
    <List title={`Chapters (${chapters.length})`} className="max-h-72 overflow-y-auto" data-testid="now-playing-chapters">
      {chapters.map((ch) => (
        <ListRow
          key={ch.id}
          title={`${ch.chapter_index + 1}. ${ch.title}`}
          trailing={<span className="text-xs tabular-nums text-muted-foreground">{formatDurationMs(ch.start_ms)}</span>}
          active={ch.id === activeId}
          aria-current={ch.id === activeId ? "true" : undefined}
          onClick={() => onSeek(ch.start_ms)}
        />
      ))}
    </List>
  );
}
