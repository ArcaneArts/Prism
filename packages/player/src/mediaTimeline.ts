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
  media: MediaClock & Pick<HTMLMediaElement, "seekable" | "duration" | "addEventListener">,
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
    // WebKit can show frame zero while paused, then jump to the live edge on Play.
    // Anchor growing playlists explicitly. Avoid seeking again on a finished
    // playlist that already decoded the requested frame.
    if (!Number.isFinite(media.duration) || Math.round(media.currentTime * 1000) !== offsetMs) {
      media.currentTime = offsetMs / 1000;
    }
  }, { once: true, signal });
  signal.addEventListener("abort", () => {
    if (timelines.get(media) === timeline) timelines.delete(media);
  }, { once: true });
}
