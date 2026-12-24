type MediaClock = Pick<HTMLMediaElement, "src" | "currentTime">;

interface NativeTimeline {
  src: string;
  startMs: number;
  durationMs: number;
  pendingMs: number | null;
  seek: (targetMs: number) => void;
}

const timelines = new WeakMap<MediaClock, NativeTimeline>();

function nativeTimeline(media: MediaClock) {
  const timeline = timelines.get(media);
  return timeline?.src === media.src ? timeline : undefined;
}

export function mediaStartMs(media: MediaClock): number {
  return nativeTimeline(media)?.startMs ?? 0;
}

/** A file's stated length can run slightly past its last frame. An end before this is suspect. */
export const EARLY_END_MS = 2_000;

export function mediaPositionMs(media: MediaClock): number {
  const timeline = nativeTimeline(media);
  return timeline?.pendingMs ?? (timeline?.startMs ?? 0) + media.currentTime * 1000;
}

export function mediaDurationMs(media: MediaClock & Pick<HTMLMediaElement, "duration">): number | null {
  const timeline = nativeTimeline(media);
  if (timeline && timeline.durationMs > 0) return timeline.durationMs;
  if (!Number.isFinite(media.duration) || media.duration <= 0) return null;
  return (timeline?.startMs ?? 0) + media.duration * 1000;
}

export function seekMediaMs(media: MediaClock, positionMs: number) {
  const timeline = nativeTimeline(media);
  const targetMs = Math.max(0, Math.round(positionMs));
  if (timeline) timeline.seek(targetMs);
  else media.currentTime = targetMs / 1000;
}

function withinPlaylist(ranges: TimeRanges, seconds: number) {
  for (let index = 0; index < ranges.length; index++) {
    const end = ranges.end(index);
    if (Number.isFinite(end) && seconds >= ranges.start(index) && seconds < end) return true;
  }
  return false;
}

export function bindNativeHlsTimeline(
  media: MediaClock & Pick<HTMLMediaElement, "seekable" | "buffered" | "duration" | "addEventListener">,
  { startMs, durationMs, targetMs, reopen, signal }: {
    startMs: number;
    durationMs: number;
    targetMs: number;
    reopen: (positionMs: number) => void;
    signal: AbortSignal;
  },
) {
  const timeline: NativeTimeline = {
    src: media.src, startMs, durationMs, pendingMs: targetMs,
    seek(requestedMs) {
      const positionMs = durationMs > 0 ? Math.min(requestedMs, durationMs) : requestedMs;
      const seconds = (positionMs - startMs) / 1000;
      timeline.pendingMs = null;
      if (seconds === 0 || withinPlaylist(media.seekable, seconds)) media.currentTime = seconds;
      else reopen(positionMs);
    },
  };
  timelines.set(media, timeline);
  media.addEventListener("canplay", () => {
    if (nativeTimeline(media) !== timeline || timeline.pendingMs === null) return;
    const offsetMs = Math.max(0, timeline.pendingMs - startMs);
    timeline.pendingMs = null;
    // Older workers can leave WebKit paused at zero with only the live edge
    // buffered. Seeking over an already buffered opening can freeze on Play.
    const buffered = media.buffered;
    const atLiveEdge = offsetMs === 0 && !Number.isFinite(media.duration) &&
      buffered.length > 0 && Math.round(buffered.start(0) * 1000) > 0;
    if (atLiveEdge || Math.round(media.currentTime * 1000) !== offsetMs) {
      media.currentTime = offsetMs / 1000;
    }
  }, { once: true, signal });
  signal.addEventListener("abort", () => {
    if (timelines.get(media) === timeline) timelines.delete(media);
  }, { once: true });
}
