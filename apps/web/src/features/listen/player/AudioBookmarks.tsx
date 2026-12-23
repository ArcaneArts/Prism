import { BookmarkPlus } from "lucide-react";
import { formatTimestamp } from "@prism/player";
import { Button } from "@prism/ui";
import { AnnotationsPanel } from "../../read/readers/AnnotationsPanel";
import { useAnnotations } from "../../../lib/useAnnotations";

interface AudioBookmarksProps {
  itemId: string;
  title: string;
  author: string | null | undefined;
  positionMs: number;
  chapterTitle: string | null;
  onSeek: (ms: number) => void;
}

/** Timestamp bookmarks + notes for audiobooks / podcasts, synced across devices. */
export function AudioBookmarks({
  itemId,
  title,
  author,
  positionMs,
  chapterTitle,
  onSeek,
}: AudioBookmarksProps) {
  const api = useAnnotations(itemId);
  return (
    <div data-testid="audio-bookmarks">
      <AnnotationsPanel
        key={`${api.owner}:${itemId}`}
        title={title}
        author={author}
        api={api}
        heading="Bookmarks"
        emptyText="No bookmarks yet"
        action={
          <Button
            size="sm"
            variant="outline"
            onClick={() =>
              void api.create({
                kind: "bookmark",
                locator: {
                  type: "audio_time",
                  position_ms: Math.max(0, Math.round(positionMs)),
                  end_position_ms: null,
                },
                chapter_title: chapterTitle,
                selected_text: null,
                note_markdown: null,
                color: null,
              })
            }
            data-testid="audio-bookmark-btn"
          >
            <BookmarkPlus className="h-3.5 w-3.5" /> Bookmark{" "}
            {formatTimestamp(positionMs)}
          </Button>
        }
        className="max-h-80 w-full rounded-xl"
        onJump={(a) => {
          if (a.locator.type === "audio_time") onSeek(a.locator.position_ms);
        }}
      />
    </div>
  );
}
