import { useCallback, useEffect, useRef } from "react";
import { PrismApiError, type PlayerSnapshot } from "@prism/api-client";
import { mediaPositionMs } from "@prism/player";
import { useLatest } from "@prism/ui";
import { progressOwner } from "./progressSync";
import { prismClient } from "./store";

type PlayerSource = {
  sessionId: string;
  signal: AbortSignal;
  owner: string | null;
} & (
  | { media: HTMLMediaElement; baseMs?: number }
  | { snapshot: () => PlayerSnapshot | null }
);

function mediaSnapshot(media: HTMLMediaElement, baseMs = 0): PlayerSnapshot | null {
  if (media.error || media.ended || media.readyState < media.HAVE_METADATA) return null;
  if (media.paused && media.readyState < media.HAVE_CURRENT_DATA) return null;
  const position = baseMs + mediaPositionMs(media);
  if (!Number.isFinite(position)) return null;
  const buffering = media.seeking || media.readyState < media.HAVE_FUTURE_DATA;
  return { state: media.paused ? "paused" : buffering ? "buffering" : "playing", position_ms: Math.max(0, Math.round(position)) };
}

export function usePlayerPresence(eligible: boolean) {
  const enabled = useLatest(eligible);
  const notify = useRef<(() => void) | null>(null);
  useEffect(() => notify.current?.(), [eligible]);

  return useCallback((source: PlayerSource) => {
    const { sessionId, signal, owner } = source;
    if (!owner || signal.aborted) return;
    let sequence = 0;
    let visible = false;
    let unavailable = false;
    let away = false;
    let pending: number | undefined;
    const publish = () => {
      window.clearTimeout(pending);
      pending = undefined;
      if (unavailable || owner !== progressOwner()) return;
      const playback = signal.aborted || away || !enabled.current ? null
        : "media" in source ? mediaSnapshot(source.media, source.baseMs) : source.snapshot();
      if (playback && !Number.isSafeInteger(playback.position_ms)) return;
      if (!visible && !playback) return;
      visible = Boolean(playback);
      const report = { sequence: ++sequence, playback };
      const controller = new AbortController();
      const timeout = window.setTimeout(() => controller.abort(), 8000);
      void prismClient.reportPlayer(sessionId, report, { signal: controller.signal, keepalive: !playback })
        .catch((error: unknown) => {
          if (report.sequence !== sequence) return;
          if (error instanceof PrismApiError && [403, 404, 405].includes(error.status)) unavailable = true;
          if (!playback) visible = true;
        })
        .finally(() => window.clearTimeout(timeout));
    };
    const changed = () => {
      if (pending === undefined && !signal.aborted) pending = window.setTimeout(publish, 100);
    };
    if ("media" in source) {
      for (const event of ["loadeddata", "playing", "pause", "waiting", "seeked", "error", "ended"]) {
        source.media.addEventListener(event, changed, { signal });
      }
    }
    window.addEventListener("pagehide", () => { away = true; publish(); }, { signal });
    window.addEventListener("pageshow", () => { away = false; changed(); }, { signal });
    const interval = window.setInterval(publish, 5000);
    notify.current = publish;
    signal.addEventListener("abort", () => {
      window.clearInterval(interval);
      if (notify.current === publish) notify.current = null;
      publish();
    }, { once: true });
    changed();
    return changed;
  }, [enabled]);
}
