import { useEffect, useMemo, useState, type ReactNode } from "react";
import { findTrickplayCue, mediaDurationMs, mediaPositionMs, parseTrickplayVtt, seekMediaMs, type TrickplayCue } from "@prism/player";
import { Scrubber, clockLabel, type ScrubMark } from "@prism/ui";
import { useTrickplay } from "../lib/queries";

const NO_CUES: readonly TrickplayCue[] = [];

export function useTrickplayCues(
  vttArtifactId: string | null | undefined,
  spriteArtifactId: string | null | undefined,
): readonly TrickplayCue[] {
  const query = useTrickplay(vttArtifactId ?? null, spriteArtifactId ?? null);
  const data = query.isSuccess ? query.data : null;
  const [preview, setPreview] = useState<{ source: Blob; cues: TrickplayCue[] } | null>(null);
  useEffect(() => {
    if (!data) {
      setPreview(null);
      return;
    }
    const spriteUrl = URL.createObjectURL(data.sprite);
    const cues = parseTrickplayVtt(data.vtt).map((cue) => ({ ...cue, spriteUrl }));
    setPreview({ source: data.sprite, cues });
    return () => URL.revokeObjectURL(spriteUrl);
  }, [data]);
  return preview && preview.source === data?.sprite ? preview.cues : NO_CUES;
}

/** One trickplay frame (a crop of the sprite sheet) with its time under it. */
export function TrickplayFrame({ cue, timeMs }: { cue: TrickplayCue; timeMs: number }) {
  return (
    <div
      className="overflow-hidden rounded-lg bg-black shadow-2xl ring-1 ring-white/15"
      style={{ width: cue.w }}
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
        {clockLabel(timeMs)}
      </div>
    </div>
  );
}

/** The scrub preview for a video: its trickplay frame when it has them, else the time. */
export function trickplayPreview(cues: readonly TrickplayCue[]): ((timeMs: number) => ReactNode) | undefined {
  if (cues.length === 0) return undefined;
  return (timeMs) => {
    const cue = findTrickplayCue(cues, timeMs);
    return cue ? <TrickplayFrame cue={cue} timeMs={timeMs} /> : (
      <div className="rounded-md bg-black/85 px-2 py-0.5 text-[11px] font-medium tabular-nums text-white">{clockLabel(timeMs)}</div>
    );
  };
}

/** The clock and thumb use the same absolute media timeline, including after HLS reopens. */
export function TrickplayScrubBar({
  video, cues, marks, startPositionMs, onSeekWhileLoading,
}: {
  video: HTMLVideoElement | null;
  cues: readonly TrickplayCue[];
  marks: readonly ScrubMark[];
  startPositionMs: number;
  onSeekWhileLoading: (positionMs: number) => void;
}) {
  const [durationMs, setDurationMs] = useState(0);
  const [positionMs, setPositionMs] = useState<number | null>(null);
  const [dragMs, setDragMs] = useState<number | null>(null);
  const preview = useMemo(() => trickplayPreview(cues), [cues]);

  useEffect(() => {
    if (!video) return;
    const sync = () => {
      const duration = mediaDurationMs(video);
      // Keep the timeline usable while a seek reloads a converted stream.
      if (duration) setDurationMs(Math.round(duration));
      setPositionMs(video.readyState ? Math.round(mediaPositionMs(video)) : null);
    };
    sync();
    const events = ["loadedmetadata", "emptied", "durationchange", "timeupdate", "seeked"];
    for (const event of events) video.addEventListener(event, sync);
    return () => {
      for (const event of events) video.removeEventListener(event, sync);
    };
  }, [video]);

  const duration = durationMs || cues.at(-1)?.endMs || 0;
  const position = positionMs ?? startPositionMs;
  return (
    <div className="relative flex w-full items-center gap-3 text-xs font-medium tabular-nums text-white"
      data-testid="trickplay-scrub-container">
      <span data-testid="video-elapsed">{clockLabel(dragMs ?? position)}</span>
      <Scrubber
        variant="overlay"
        label="Preview timeline"
        className="prism-video-timeline h-11 min-w-0 flex-1 max-sm:h-11"
        positionMs={position}
        durationMs={duration}
        disabled={!video}
        marks={marks}
        renderPreview={preview}
        onScrub={setDragMs}
        onSeek={(ms) => {
          if (video?.readyState) seekMediaMs(video, ms);
          else onSeekWhileLoading(ms);
          setPositionMs(ms);
        }}
        data-testid="trickplay-scrub"
      />
      <span data-testid="video-duration">{duration ? clockLabel(duration) : "–:––"}</span>
    </div>
  );
}
