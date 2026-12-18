import { Pause, Play, Repeat, RotateCcw, RotateCw, Shuffle, SkipBack, SkipForward } from "lucide-react";
import { Button, IconButton, cn } from "@prism/ui";
import { useAudioStore } from "../../../lib/audioStore";

/**
 * Transport buttons. In the bar, phones keep only play and next so the title has room; the
 * now-playing sheet shows the full row there instead (and hides it where the bar already has it).
 */
export function Transport({ variant }: { variant: "bar" | "sheet" }) {
  const { isPlaying, positionMs, shuffle, repeat, togglePlay, next, prev, requestSeekMs, toggleShuffle, cycleRepeat } = useAudioStore();
  const bar = variant === "bar";
  const wideOnly = bar ? "hidden sm:inline-flex" : undefined;
  const size = bar ? "sm" : "md";
  return (
    <div className={cn("flex shrink-0 items-center", bar ? "gap-1" : "justify-center gap-2 sm:hidden")}>
      <IconButton icon={Shuffle} label="Shuffle" size={size} active={shuffle} className={wideOnly} onClick={toggleShuffle} />
      <IconButton
        icon={RotateCcw}
        label="Back 15s"
        size={size}
        className={wideOnly}
        onClick={() => requestSeekMs(Math.max(0, positionMs - 15_000))}
      />
      <IconButton icon={SkipBack} label="Previous" size={size} className={wideOnly} onClick={prev} />
      <Button
        size="icon"
        className={bar ? "h-9 w-9 rounded-full" : "h-12 w-12 rounded-full"}
        onClick={togglePlay}
        aria-label={isPlaying ? "Pause" : "Play"}
        data-testid={bar ? "mini-player-toggle" : "now-playing-toggle"}
      >
        {isPlaying ? <Pause className="h-4 w-4 fill-current" /> : <Play className="ml-0.5 h-4 w-4 fill-current" />}
      </Button>
      <IconButton icon={SkipForward} label="Next" size={size} className={bar ? "max-sm:h-9 max-sm:w-9" : undefined} onClick={next} />
      <IconButton icon={RotateCw} label="Forward 30s" size={size} className={wideOnly} onClick={() => requestSeekMs(positionMs + 30_000)} />
      <IconButton icon={Repeat} label={`Repeat: ${repeat}`} size={size} active={repeat !== "off"} className={wideOnly} onClick={cycleRepeat} />
    </div>
  );
}
