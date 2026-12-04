import { ChevronDown, ChevronUp, X } from "lucide-react";
import { formatDurationMs } from "@prism/player";
import { BarBlur, IconButton, cn, useContentBelow } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";
import { Transport } from "./Transport";
import type { PlayerEngine } from "./usePlayerEngine";

/** Height of the bar (progress line + row); the now-playing sheet stops right above it. */
export const MINI_BAR_HEIGHT = "4.25rem";

/** The persistent bar: progress, what's playing, transport, expand and stop. Sits on the phone tab bar. */
export function MiniBar({ engine, coverUrl }: { engine: PlayerEngine; coverUrl: string | null }) {
  const { positionMs, durationMs, expanded, setExpanded, stop } = useAudioStore();
  const { currentItem: item, activeChapter, errorMsg, deliveryLabel } = engine;
  const contentBelow = useContentBelow();
  if (!item) return null;
  const pct = durationMs > 0 ? Math.min(100, (positionMs / durationMs) * 100) : 0;

  return (
    <div
      className="fixed inset-x-0 z-40"
      style={{ bottom: "var(--prism-bottom-bar, 0px)", height: MINI_BAR_HEIGHT }}
      data-testid="mini-player"
    >
      {/* Tapers above the bar while content (or the open now-playing sheet) is under it. */}
      <BarBlur edge="top" overhang={contentBelow || expanded} />
      <div className="h-1 w-full bg-muted">
        <div className="h-full bg-tint-500 transition-[width]" style={{ width: `${pct}%` }} />
      </div>
      <div className="mx-auto flex h-16 max-w-7xl items-center justify-between gap-3 px-4 sm:gap-4">
        <div className="flex min-w-0 flex-1 items-center gap-3">
          {coverUrl && <img src={coverUrl} alt="" className="h-10 w-10 shrink-0 rounded object-cover" />}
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

        <Transport variant="bar" />

        <div className="flex shrink-0 items-center gap-1 sm:gap-2">
          <span className="hidden text-xs tabular-nums text-muted-foreground md:inline">
            {formatDurationMs(positionMs)} / {formatDurationMs(durationMs)}
          </span>
          <IconButton
            icon={expanded ? ChevronDown : ChevronUp}
            label={expanded ? "Collapse" : "Now playing"}
            size="sm"
            onClick={() => setExpanded(!expanded)}
            data-testid="mini-player-expand"
          />
          <IconButton icon={X} label="Stop" size="sm" onClick={stop} />
        </div>
      </div>
    </div>
  );
}
