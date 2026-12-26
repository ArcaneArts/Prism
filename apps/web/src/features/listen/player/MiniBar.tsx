import { useState } from "react";
import { ChevronDown, ChevronUp, X } from "lucide-react";
import { formatDurationMs } from "@prism/player";
import { ArtworkImage, IconButton, Scrubber, cn } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";
import { Transport } from "./Transport";
import type { PlayerEngine } from "./usePlayerEngine";

/** Collapsed height of the bar (progress line + control row); used for page bottom clearance. */
export const MINI_BAR_HEIGHT = "4.25rem";

/**
 * The persistent bottom control row: the scrub line along its top edge, what's playing on the
 * left, mathematically centered transport controls in the middle, and time / expand / stop on
 * the right.
 */
export function MiniBar({ engine, coverUrl }: { engine: PlayerEngine; coverUrl: string | null }) {
  const { positionMs, durationMs, chapters, expanded, setExpanded, requestSeekMs, stop } = useAudioStore();
  const { currentItem: item, activeChapter, errorMsg, reconnecting, deliveryLabel } = engine;
  // While dragging, the clock shows where the playhead will land.
  const [scrubMs, setScrubMs] = useState<number | null>(null);
  if (!item) return null;

  return (
    <div>
      {/* A rounded line in the accent with a soft blurred glow under it; drag or tap it to seek. */}
      <Scrubber
        variant="line"
        positionMs={positionMs}
        durationMs={durationMs}
        marks={chapters.map((c) => ({ atMs: c.start_ms, label: c.title }))}
        onSeek={requestSeekMs}
        onScrub={setScrubMs}
        data-testid="mini-player-scrub"
      />
      {/* Phones: the buttons are one evenly spaced row of equal 36px targets. */}
      <div className="mx-auto grid h-16 max-w-7xl grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-1 px-4 sm:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] sm:gap-4">
        <div className="flex min-w-0 items-center gap-3 pr-2 sm:pr-0">
          {coverUrl && (
            <ArtworkImage
              src={coverUrl}
              alt=""
              className="h-10 w-10 shrink-0 rounded-md object-cover shadow-md ring-1 ring-white/10"
            />
          )}
          <div className="min-w-0">
            <div className="truncate text-sm font-medium" data-testid="mini-player-title">
              {item.title}
            </div>
            <div
              className={cn("truncate text-xs", errorMsg ? "text-destructive" : "text-muted-foreground")}
              data-testid="mini-player-subtitle"
            >
              {errorMsg ?? (reconnecting ? deliveryLabel : null) ?? activeChapter?.title ?? item.authorOrArtist ?? deliveryLabel}
            </div>
          </div>
        </div>

        <div className="justify-self-center">
          <Transport variant="bar" />
        </div>

        <div className="flex shrink-0 items-center justify-self-end gap-1 sm:gap-2">
          <span className="hidden text-xs tabular-nums text-muted-foreground md:inline" data-testid="mini-player-time">
            {formatDurationMs(scrubMs ?? positionMs)} / {formatDurationMs(durationMs)}
          </span>
          <IconButton
            icon={expanded ? ChevronDown : ChevronUp}
            label={expanded ? "Collapse" : "Now playing"}
            size="sm"
            className="max-sm:h-9 max-sm:w-9"
            onClick={() => setExpanded(!expanded)}
            data-testid="mini-player-expand"
          />
          <IconButton icon={X} label="Stop" size="sm" className="max-sm:h-9 max-sm:w-9" onClick={stop} />
        </div>
      </div>
    </div>
  );
}
