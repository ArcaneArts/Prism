import { BookmarkPlus } from "lucide-react";
import { formatTimestamp } from "@prism/player";
import { Button, Card } from "@prism/ui";
import { useAnnotations } from "../lib/useAnnotations";
import { AnnotationsPanel } from "./AnnotationsPanel";

interface AudioBookmarksProps {
  itemId: string;
  title: string;
  author: string | null | undefined;
  positionMs: number;
  chapterTitle: string | null;
  onSeek: (ms: number) => void;
}

/** Timestamp bookmarks + notes for audiobooks / podcasts, synced across devices. */
export function AudioBookmarks({ itemId, title, author, positionMs, chapterTitle, onSeek }: AudioBookmarksProps) {
  const api = useAnnotations(itemId);
  return (
    <Card className="p-0 overflow-hidden bg-zinc-900/60" data-testid="audio-bookmarks">
      <div className="flex items-center gap-2 px-4 py-3 border-b border-zinc-800">
        <h3 className="text-xs font-semibold uppercase tracking-wider text-muted-foreground flex-1">Bookmarks</h3>
        <Button
          size="sm"
          variant="outline"
          onClick={() =>
            void api.create({
              kind: "bookmark",
              locator: { type: "audio_time", position_ms: Math.max(0, Math.round(positionMs)), end_position_ms: null },
              chapter_title: chapterTitle,
              selected_text: null,
              note_markdown: null,
              color: null,
            })
          }
          data-testid="audio-bookmark-btn"
        >
          <BookmarkPlus className="h-3.5 w-3.5 mr-1" /> Bookmark {formatTimestamp(positionMs)}
        </Button>
      </div>
      <AnnotationsPanel
        title={title}
        author={author}
        api={api}
        className="w-full max-h-72 border-l-0"
        onJump={(a) => {
          if (a.locator.type === "audio_time") onSeek(a.locator.position_ms);
        }}
      />
    </Card>
  );
}
