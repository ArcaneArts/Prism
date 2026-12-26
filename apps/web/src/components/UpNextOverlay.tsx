import { useEffect, useRef, useState } from "react";
import { Play, Tv, X } from "lucide-react";
import type { MediaItemSummaryDto } from "@prism/api-client";
import { ArtworkImage, Button } from "@prism/ui";
import { artUrl } from "../features/detail/parts";
import { focusOnTv } from "../features/tv/tvMode";

const COUNTDOWN_SECS = 10;

function episodeBadge(ep: MediaItemSummaryDto): string | null {
  if (ep.season_number == null || ep.episode_number == null) return null;
  return `S${String(ep.season_number).padStart(2, "0")}E${String(ep.episode_number).padStart(2, "0")}`;
}

/**
 * Floating "Up Next" countdown card shown when an episode ends or enters its credits marker.
 * Offers Play now and Cancel, and starts the next episode automatically when the countdown hits 0.
 */
export function UpNextOverlay({
  nextEpisode,
  onPlayNow,
  onCancel,
}: {
  nextEpisode: MediaItemSummaryDto;
  onPlayNow: () => void;
  onCancel: () => void;
}) {
  const [secondsLeft, setSecondsLeft] = useState(COUNTDOWN_SECS);
  const playNow = useRef<HTMLButtonElement>(null);
  // After Skip Credits, which appears at the same moment.
  useEffect(() => focusOnTv(playNow.current), []);

  useEffect(() => {
    setSecondsLeft(COUNTDOWN_SECS);
  }, [nextEpisode.id]);

  useEffect(() => {
    if (secondsLeft <= 0) {
      onPlayNow();
      return;
    }
    const timer = window.setTimeout(() => setSecondsLeft((s) => s - 1), 1000);
    return () => window.clearTimeout(timer);
  }, [secondsLeft, onPlayNow]);

  const thumb = artUrl(nextEpisode.backdrop_artifact_id ?? nextEpisode.poster_artifact_id);
  const code = episodeBadge(nextEpisode);

  return (
    <div
      className="prism-rise-in pointer-events-auto z-20 flex w-80 max-w-[calc(100vw-3rem)] flex-col gap-3 rounded-xl bg-zinc-950/90 p-3.5 text-white shadow-2xl backdrop-blur-md"
      role="status"
      data-testid="up-next-overlay"
      data-next-id={nextEpisode.id}
    >
      <div className="flex items-start gap-3">
        {thumb ? (
          <ArtworkImage
            src={thumb}
            alt=""
            className="h-14 w-24 shrink-0 rounded-md object-cover bg-zinc-800"
          />
        ) : (
          <div className="grid h-14 w-24 shrink-0 place-items-center rounded-md bg-zinc-800 text-zinc-400">
            <Tv className="h-5 w-5" />
          </div>
        )}
        <div className="min-w-0 flex-1">
          <p className="text-[11px] font-medium uppercase tracking-wider text-zinc-400">
            Up next · <span data-testid="up-next-countdown">Playing in {secondsLeft}s</span>
          </p>
          <p className="mt-0.5 truncate text-sm font-semibold text-white" data-testid="up-next-title">
            {code ? `${code} · ` : ""}
            {nextEpisode.title}
          </p>
          {nextEpisode.overview && (
            <p className="mt-0.5 line-clamp-2 text-xs text-zinc-400">{nextEpisode.overview}</p>
          )}
        </div>
      </div>
      <div className="flex items-center justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={onCancel} data-testid="up-next-cancel">
          <X className="h-3.5 w-3.5" />
          Cancel
        </Button>
        <Button ref={playNow} size="sm" onClick={onPlayNow} data-testid="up-next-play-now">
          <Play className="h-3.5 w-3.5" />
          Play now
        </Button>
      </div>
    </div>
  );
}
