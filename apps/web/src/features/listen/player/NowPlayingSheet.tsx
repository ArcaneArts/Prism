import { BookHeadphones, ChevronDown, Disc3, Mic, ShieldCheck } from "lucide-react";
import { ArtPlaceholder, Badge, IconButton } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";
import { AudioBookmarks } from "./AudioBookmarks";
import { MINI_BAR_HEIGHT } from "./MiniBar";
import { ChapterList } from "./ChapterList";
import { LyricsPanel } from "./LyricsPanel";
import { PlaybackSettings } from "./PlaybackSettings";
import { Transport } from "./Transport";
import type { PlayerEngine } from "./usePlayerEngine";

const PLACEHOLDER = { audiobook: BookHeadphones, podcast_episode: Mic } as const;
const BOOKMARKABLE = new Set(["audiobook", "podcast_episode"]);

/**
 * The expanded player: cover, title, delivery, playback settings on one side; bookmarks,
 * chapters and synced lyrics on the other. Fills the space between the header and the mini bar.
 */
export function NowPlayingSheet({ engine, coverUrl }: { engine: PlayerEngine; coverUrl: string | null }) {
  const { positionMs, chapters, lyricsLrc, requestSeekMs, setExpanded } = useAudioStore();
  const { currentItem: item, activeChapter, deliveryLabel } = engine;
  if (!item) return null;

  return (
    <div
      className="prism-fade-in fixed inset-x-0 z-30 overflow-y-auto bg-[color-mix(in_oklab,var(--color-background)_96%,transparent)] p-4 backdrop-blur-lg md:p-6"
      style={{ top: "calc(3.5rem + var(--app-inset-top))", bottom: `calc(${MINI_BAR_HEIGHT} + var(--prism-bottom-bar, 0px))` }}
      data-testid="now-playing-sheet"
    >
      <div className="mx-auto grid max-w-5xl gap-8 md:grid-cols-2">
        <div className="space-y-5">
          <div className="-mb-3 flex justify-end">
            <IconButton icon={ChevronDown} label="Collapse" onClick={() => setExpanded(false)} />
          </div>
          <div className="mx-auto aspect-square w-full max-w-64 overflow-hidden md:max-w-xs rounded-2xl bg-muted shadow-2xl">
            {coverUrl ? (
              <img src={coverUrl} alt={item.title} className="h-full w-full object-cover" />
            ) : (
              <ArtPlaceholder seed={item.title} icon={PLACEHOLDER[item.itemKind as keyof typeof PLACEHOLDER] ?? Disc3} />
            )}
          </div>
          <div className="space-y-1 text-center">
            <h2 className="text-xl font-bold">{item.title}</h2>
            {(item.authorOrArtist ?? item.subtitle) && (
              <p className="text-sm text-muted-foreground">{item.authorOrArtist ?? item.subtitle}</p>
            )}
            {deliveryLabel && (
              <Badge variant="outline" className="mt-1">
                <ShieldCheck className="mr-1 h-3 w-3" />
                {deliveryLabel}
              </Badge>
            )}
          </div>
          <Transport variant="sheet" />
          <PlaybackSettings engine={engine} />
        </div>

        <div className="space-y-6">
          {BOOKMARKABLE.has(item.itemKind) && (
            <AudioBookmarks
              itemId={item.id}
              title={item.title}
              author={item.authorOrArtist}
              positionMs={positionMs}
              chapterTitle={activeChapter?.title ?? null}
              onSeek={requestSeekMs}
            />
          )}
          <ChapterList chapters={chapters} activeId={activeChapter?.id ?? null} onSeek={requestSeekMs} />
          <LyricsPanel lrc={lyricsLrc} positionMs={positionMs} onSeek={requestSeekMs} />
        </div>
      </div>
    </div>
  );
}
