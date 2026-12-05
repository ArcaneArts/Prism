import { ChevronDown, ChevronUp, X } from "lucide-react";
import { formatDurationMs } from "@prism/player";
import { IconButton, cn } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";
import { Transport } from "./Transport";
import type { PlayerEngine } from "./usePlayerEngine";

/** Collapsed height of the bar (progress line + control row); used for page bottom clearance. */
export const MINI_BAR_HEIGHT = "4.25rem";

/**
 * The persistent bottom control row: progress line, what's playing on the left, mathematically
 * centered transport controls in the middle, and time / expand / stop on the right.
 */
export function MiniBar({ engine, coverUrl }: { engine: PlayerEngine; coverUrl: string | null }) {
  const { positionMs, durationMs, expanded, setExpanded, requestSeekMs, stop } = useAudioStore();
  const { currentItem: item, activeChapter, errorMsg, deliveryLabel } = engine;
  if (!item) return null;
  const pct = durationMs > 0 ? Math.min(100, (positionMs / durationMs) * 100) : 0;

  return (
    <div>
      {/* No track: a rounded line in the accent with a soft blurred glow under it. */}
      <button
        type="button"
        aria-label="Seek"
        className="group relative block h-1.5 w-full cursor-pointer rounded-full transition-[height] hover:h-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        onClick={(e) => {
          if (durationMs <= 0) return;
          const rect = e.currentTarget.getBoundingClientRect();
          const ratio = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
          requestSeekMs(Math.round(ratio * durationMs));
        }}
      >
        <span aria-hidden className="absolute inset-y-0 left-0 rounded-full bg-tint-500 opacity-70 blur-[3px] transition-[width]" style={{ width: `${pct}%` }} />
        <span className="relative block h-full rounded-full bg-tint-500 blur-[0.5px] transition-[width]" style={{ width: `${pct}%` }} />
      </button>
      {/* Phones: the buttons are one evenly spaced row of equal 36px targets. */}
      <div className="mx-auto grid h-16 max-w-7xl grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-1 px-4 sm:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] sm:gap-4">
        <div className="flex min-w-0 items-center gap-3 pr-2 sm:pr-0">
          {coverUrl && (
            <img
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
              {errorMsg ?? activeChapter?.title ?? item.authorOrArtist ?? deliveryLabel}
            </div>
          </div>
        </div>

        <div className="justify-self-center">
          <Transport variant="bar" />
        </div>

        <div className="flex shrink-0 items-center justify-self-end gap-1 sm:gap-2">
          <span className="hidden text-xs tabular-nums text-muted-foreground md:inline">
            {formatDurationMs(positionMs)} / {formatDurationMs(durationMs)}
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
