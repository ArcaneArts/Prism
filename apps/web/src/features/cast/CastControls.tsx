import { Airplay, Cast, Pause, Play, Tv, X } from "lucide-react";
import { formatDurationMs } from "@prism/player";
import { Button, Card, Select, cn } from "@prism/ui";
import { receiverStatusText } from "./castTracks";
import type { CastingController } from "./useCasting";

/** AirPlay (on WebKit) and Chromecast buttons for the video and audio players. */
export function CastButtons({ casting }: { casting: CastingController }) {
  const { airplaySupported, airplayActive, airplayRouteName, triggerAirPlay, castState, startChromecast, stopChromecast } =
    casting;
  const airplayLabel = airplayActive ? (airplayRouteName ?? "AirPlay on") : "AirPlay";
  return (
    <>
      {airplaySupported && (
        <Button
          variant={airplayActive ? "default" : "outline"}
          size="sm"
          onClick={triggerAirPlay}
          data-testid="airplay-btn"
          data-active={airplayActive ? "true" : "false"}
          title={airplayActive ? `Playing on ${airplayRouteName ?? "AirPlay"}` : "AirPlay"}
          aria-label={airplayActive ? `AirPlay: playing on ${airplayRouteName ?? "an AirPlay device"}` : "AirPlay"}
        >
          <Airplay className="h-4 w-4" />
          <span className="hidden max-w-[10rem] truncate sm:inline" data-testid="airplay-label">
            {airplayLabel}
          </span>
        </Button>
      )}
      <Button
        variant={castState.active ? "default" : "outline"}
        size="sm"
        disabled={castState.busy}
        onClick={() => (castState.active ? stopChromecast() : void startChromecast())}
        data-testid="chromecast-btn"
        data-active={castState.active ? "true" : "false"}
        title={castState.active ? `Casting to ${castState.receiverName}` : "Cast"}
      >
        <Cast className="h-4 w-4" />
        <span className="hidden sm:inline">
          {castState.busy ? "Connecting…" : castState.active ? castState.receiverName : "Cast"}
        </span>
      </Button>
    </>
  );
}

/** Remote transport shown while an item is casting to a Chromecast receiver. */
export function CastActiveBar({
  casting,
  title,
  className,
}: {
  casting: CastingController;
  title: string;
  className?: string;
}) {
  const { castState, toggleCastPlayPause, seekCastSec, stopChromecast, setCastSubtitle } = casting;
  if (!castState.active) return null;
  const maxSec = Math.max(1, Math.round(castState.durationSec || 1));
  const posSec = Math.min(maxSec, Math.max(0, Math.round(castState.positionSec)));

  return (
    <Card className={cn("w-full max-w-lg space-y-4 p-4 sm:p-5", className)} data-testid="cast-active-bar">
      <div className="flex items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-3">
          <div className="grid size-10 shrink-0 place-items-center rounded-full bg-tint-950 text-tint-300">
            <Tv className="size-5" />
          </div>
          <div className="min-w-0">
            <div className="truncate text-sm font-semibold" data-testid="cast-receiver-name">
              Casting to {castState.receiverName}
            </div>
            <div className="truncate text-xs text-muted-foreground">{title}</div>
          </div>
        </div>
        <Button size="sm" variant="ghost" onClick={stopChromecast} data-testid="cast-disconnect-btn">
          <X className="size-4" />
          Stop
        </Button>
      </div>

      {castState.receiverStatus && (
        <p
          className={cn(
            "text-xs",
            castState.receiverStatus.mode === "error" ? "text-danger" : "text-muted-foreground",
          )}
          role={castState.receiverStatus.mode === "error" ? "alert" : "status"}
          data-testid="cast-receiver-status"
          data-mode={castState.receiverStatus.mode}
        >
          {receiverStatusText(castState.receiverStatus)}
        </p>
      )}

      <div className="flex items-center gap-3">
        <Button
          size="icon"
          variant="outline"
          onClick={toggleCastPlayPause}
          aria-label={castState.paused ? "Resume cast" : "Pause cast"}
          data-testid="cast-play-pause-btn"
        >
          {castState.paused ? <Play className="size-4" /> : <Pause className="size-4" />}
        </Button>
        <div className="min-w-0 flex-1 space-y-1">
          <input
            type="range"
            min={0}
            max={maxSec}
            value={posSec}
            onChange={(e) => seekCastSec(Number(e.target.value))}
            aria-label="Cast position"
            className="w-full cursor-pointer accent-[var(--color-primary)]"
            data-testid="cast-seek-slider"
          />
          <div className="flex justify-between text-xs tabular-nums text-muted-foreground" data-testid="cast-position">
            <span>{formatDurationMs(posSec * 1000)}</span>
            <span>{formatDurationMs(Math.round(castState.durationSec * 1000))}</span>
          </div>
        </div>
        {castState.subtitles.length > 0 && (
          <Select
            compact
            aria-label="Subtitles on the TV"
            className="w-auto shrink-0"
            value={String(castState.activeSubtitle ?? "off")}
            onChange={(e) => setCastSubtitle(e.target.value === "off" ? null : Number(e.target.value))}
            data-testid="cast-subtitle-select"
          >
            <option value="off">Subtitles off</option>
            {castState.subtitles.map((t) => (
              <option key={t.trackId} value={t.trackId}>
                {t.label}
              </option>
            ))}
          </Select>
        )}
      </div>
    </Card>
  );
}
