import { useState } from "react";
import { BookHeadphones, Disc3, Mic, ShieldCheck } from "lucide-react";
import { formatDurationMs } from "@prism/player";
import { ArtPlaceholder, Badge, Scrubber } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";
import { CastActiveBar, CastButtons, useCasting } from "../../cast";
import { AudioBookmarks } from "./AudioBookmarks";
import { ChapterList } from "./ChapterList";
import { LyricsPanel } from "./LyricsPanel";
import { PlaybackSettings } from "./PlaybackSettings";
import { Transport } from "./Transport";
import type { PlayerEngine } from "./usePlayerEngine";

const PLACEHOLDER = { audiobook: BookHeadphones, podcast_episode: Mic } as const;
const BOOKMARKABLE = new Set(["audiobook", "podcast_episode"]);

/**
 * The expanded upper section of the bottom player bar: larger artwork, track details, delivery
 * info, phone transport, playback settings, plus bookmarks / chapters / synced lyrics when present.
 * Lives directly inside the unified {@link MiniPlayer} bar so expanding grows the bar taller and
 * shifts its top edge blur upward instead of opening a separate full-screen modal.
 */
export function NowPlayingSheet({
  engine,
  coverUrl,
  fill = false,
}: {
  engine: PlayerEngine;
  coverUrl: string | null;
  /** The whole screen (phones): it scrolls in what's left, rather than growing up from the bar. */
  fill?: boolean;
}) {
  const { positionMs, durationMs, chapters, lyricsLrc, lyricsSource, requestSeekMs } = useAudioStore();
  const { currentItem: item, activeChapter, deliveryLabel, sessionFileId, audioEl } = engine;
  const casting = useCasting({
    itemId: item?.id ?? null,
    mediaFileId: sessionFileId,
    mediaEl: audioEl,
    getLocalPositionMs: () => positionMs,
    onHandbackPositionMs: (ms) => {
      requestSeekMs(ms);
    },
    airplay: engine.airplay,
  });
  const [scrubMs, setScrubMs] = useState<number | null>(null);
  if (!item) return null;
  const shownMs = scrubMs ?? positionMs;

  const hasSideDetails =
    BOOKMARKABLE.has(item.itemKind) || chapters.length > 0 || Boolean(lyricsLrc && lyricsLrc.trim());

  return (
    <div
      className={
        fill
          ? "prism-rise-in relative min-h-0 flex-1 overflow-y-auto px-4 pb-[max(1.5rem,env(safe-area-inset-bottom))] pt-2"
          : "prism-rise-in overflow-y-auto px-4 pb-4 pt-5 md:px-6 md:pb-5 md:pt-6"
      }
      style={
        fill
          ? undefined
          : { maxHeight: "min(28rem, calc(100dvh - 8.5rem - var(--app-inset-top) - var(--prism-bottom-bar, 0px)))" }
      }
      data-testid="now-playing-sheet"
    >
      <div
        className={
          hasSideDetails
            ? "mx-auto grid max-w-6xl items-start gap-6 md:grid-cols-[minmax(0,1.05fr)_minmax(0,0.95fr)]"
            : "mx-auto max-w-4xl"
        }
      >
        <div className="flex flex-col items-center gap-4 sm:flex-row sm:items-center sm:gap-6">
          <div className="aspect-square w-36 shrink-0 overflow-hidden rounded-2xl bg-muted shadow-[0_18px_42px_-12px_color-mix(in_oklab,var(--accent)_55%,transparent)] ring-1 ring-white/10 sm:w-44">
            {coverUrl ? (
              <img src={coverUrl} alt={item.title} className="h-full w-full object-cover" />
            ) : (
              <ArtPlaceholder
                seed={item.title}
                icon={PLACEHOLDER[item.itemKind as keyof typeof PLACEHOLDER] ?? Disc3}
              />
            )}
          </div>
          <div className="min-w-0 flex-1 space-y-3 text-center sm:text-left">
            <div className="space-y-1">
              <h2 className="truncate text-lg font-bold tracking-tight sm:text-xl">{item.title}</h2>
              {(item.authorOrArtist ?? item.subtitle) && (
                <p className="truncate text-sm text-muted-foreground">
                  {item.authorOrArtist}
                  {item.authorOrArtist && item.subtitle ? " — " : ""}
                  {item.subtitle}
                </p>
              )}
              <div className="flex flex-wrap items-center justify-center gap-2 pt-0.5 sm:justify-start">
                {deliveryLabel && (
                  <Badge variant="outline">
                    <ShieldCheck className="mr-1 h-3 w-3" />
                    {deliveryLabel}
                  </Badge>
                )}
              </div>
            </div>
            <div>
              <Scrubber
                variant="sheet"
                positionMs={positionMs}
                durationMs={durationMs}
                marks={chapters.map((c) => ({ atMs: c.start_ms, label: c.title }))}
                onSeek={requestSeekMs}
                onScrub={setScrubMs}
                data-testid="now-playing-scrub"
              />
              <div className="flex justify-between text-xs tabular-nums text-muted-foreground" data-testid="now-playing-time">
                <span>{formatDurationMs(shownMs)}</span>
                <span>-{formatDurationMs(Math.max(0, durationMs - shownMs))}</span>
              </div>
            </div>
            <Transport variant="sheet" />
            <div className="flex flex-wrap items-center justify-center gap-2 sm:justify-start">
              <PlaybackSettings engine={engine} />
              <CastButtons casting={casting} />
            </div>
            {casting.castState.active && (
              <CastActiveBar casting={casting} title={item.title} className="max-w-none" />
            )}
          </div>
        </div>

        {hasSideDetails && (
          <div className="space-y-5">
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
            <LyricsPanel lrc={lyricsLrc} source={lyricsSource} positionMs={positionMs} onSeek={requestSeekMs} />
          </div>
        )}
      </div>
    </div>
  );
}
