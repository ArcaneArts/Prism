import { useEffect, useMemo, useRef, useState } from "react";
import { findTrickplayCue, parseTrickplayVtt, type TrickplayCue } from "@prism/player";
import { useTrickplayVtt } from "../lib/queries";
import { prismClient } from "../lib/store";

function clock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

export function useTrickplayCues(
  vttArtifactId: string | null | undefined,
  spriteArtifactId: string | null | undefined,
): readonly TrickplayCue[] {
  const vttQuery = useTrickplayVtt(vttArtifactId);
  return useMemo(() => {
    const raw = vttQuery.data;
    if (!raw) return [];
    const fallbackSprite = spriteArtifactId
      ? prismClient.absoluteUrl(`/api/v1/artifacts/${spriteArtifactId}`)
      : "";
    return parseTrickplayVtt(raw, (u) => prismClient.absoluteUrl(u)).map((cue) =>
      cue.spriteUrl ? cue : { ...cue, spriteUrl: fallbackSprite },
    );
  }, [vttQuery.data, spriteArtifactId]);
}

/** Floating sprite crop + timestamp positioned above a seek bar at `pct` (0..1). */
export function TrickplayThumb({
  cue,
  timeMs,
  pct,
}: {
  cue: TrickplayCue;
  timeMs: number;
  pct: number;
}) {
  const clampedPct = Math.max(0.08, Math.min(0.92, pct));
  return (
    <div
      className="pointer-events-none absolute bottom-full z-20 mb-2 -translate-x-1/2 overflow-hidden rounded-lg bg-black shadow-2xl ring-1 ring-white/15"
      style={{ left: `${clampedPct * 100}%`, width: cue.w }}
      data-testid="trickplay-preview"
      data-xywh={`${cue.x},${cue.y},${cue.w},${cue.h}`}
      data-time-ms={Math.round(timeMs)}
    >
      <div
        style={{
          width: cue.w,
          height: cue.h,
          backgroundImage: `url("${cue.spriteUrl}")`,
          backgroundPosition: `-${cue.x}px -${cue.y}px`,
          backgroundRepeat: "no-repeat",
        }}
      />
      <div className="bg-black/85 px-2 py-0.5 text-center text-[11px] font-medium tabular-nums text-white">
        {clock(timeMs)}
      </div>
    </div>
  );
}

/**
 * Interactive trickplay preview strip for the HTML5 `<video>` player. Appears when trickplay
 * sprites exist for the video: hovering shows the exact `#xywh` sprite frame, and clicking seeks.
 */
export function TrickplayScrubBar({
  video,
  cues,
}: {
  video: HTMLVideoElement | null;
  cues: readonly TrickplayCue[];
}) {
  const trackRef = useRef<HTMLDivElement | null>(null);
  const [durationMs, setDurationMs] = useState(0);
  const [positionMs, setPositionMs] = useState(0);
  const [hover, setHover] = useState<{ pct: number; timeMs: number } | null>(null);

  useEffect(() => {
    if (!video) return;
    const sync = () => {
      if (Number.isFinite(video.duration) && video.duration > 0) {
        setDurationMs(Math.round(video.duration * 1000));
      }
      setPositionMs(Math.round(video.currentTime * 1000));
    };
    sync();
    video.addEventListener("loadedmetadata", sync);
    video.addEventListener("durationchange", sync);
    video.addEventListener("timeupdate", sync);
    return () => {
      video.removeEventListener("loadedmetadata", sync);
      video.removeEventListener("durationchange", sync);
      video.removeEventListener("timeupdate", sync);
    };
  }, [video]);

  if (!video || cues.length === 0) return null;
  const effectiveDurationMs =
    durationMs > 0 ? durationMs : (cues[cues.length - 1]?.endMs ?? 0);
  if (effectiveDurationMs <= 0) return null;

  const pctFromClientX = (clientX: number): number => {
    const rect = trackRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return 0;
    return Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
  };

  const activeCue = hover ? findTrickplayCue(cues, hover.timeMs) : null;
  const playedPct = Math.max(0, Math.min(100, (positionMs / effectiveDurationMs) * 100));

  return (
    <div
      className="absolute inset-x-6 bottom-14 z-10 mx-auto max-w-3xl select-none"
      data-testid="trickplay-scrub-container"
    >
      <div
        ref={trackRef}
        role="slider"
        tabIndex={0}
        aria-label="Preview timeline"
        aria-valuemin={0}
        aria-valuemax={effectiveDurationMs}
        aria-valuenow={positionMs}
        className="group relative flex h-6 cursor-pointer items-center"
        data-testid="trickplay-scrub"
        onPointerMove={(e) => {
          const pct = pctFromClientX(e.clientX);
          setHover({ pct, timeMs: pct * effectiveDurationMs });
        }}
        onPointerLeave={() => setHover(null)}
        onClick={(e) => {
          const pct = pctFromClientX(e.clientX);
          video.currentTime = (pct * effectiveDurationMs) / 1000;
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowRight") {
            e.preventDefault();
            video.currentTime = Math.min(effectiveDurationMs / 1000, video.currentTime + 5);
          } else if (e.key === "ArrowLeft") {
            e.preventDefault();
            video.currentTime = Math.max(0, video.currentTime - 5);
          }
        }}
      >
        {hover && activeCue && (
          <TrickplayThumb cue={activeCue} timeMs={hover.timeMs} pct={hover.pct} />
        )}
        <div className="relative h-1.5 w-full overflow-hidden rounded-full bg-white/25 transition-all group-hover:h-2">
          <div
            className="h-full rounded-full bg-primary"
            style={{ width: `${playedPct}%` }}
          />
          {hover && (
            <div
              className="absolute inset-y-0 w-0.5 bg-white"
              style={{ left: `${hover.pct * 100}%` }}
            />
          )}
        </div>
      </div>
    </div>
  );
}
