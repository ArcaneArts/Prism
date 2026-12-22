import { useCallback, useEffect, useRef } from "react";
import { PrismApiError, type PausedQueue, type PlayerAcknowledgement, type PlayerAction, type PlayerSnapshot, type PlayerTransport } from "@prism/api-client";
import { mediaPositionMs, seekMediaMs } from "@prism/player";
import { useLatest } from "@prism/ui";
import { progressOwner } from "./progressSync";
import { useServerEvent } from "./serverEvents";
import { prismClient } from "./store";

interface LocalControls {
  play(): void | Promise<void>;
  pause(): void | Promise<void>;
  seek(positionMs: number): void | Promise<void>;
  queue?(): { previous?: () => void; next?: () => void } | null;
  pausedQueue?(): PausedQueue | null;
  release?(): void | Promise<void>;
  reportAccepted?(sessionId: string): void;
}

type PlayerSource = {
  sessionId: string;
  signal: AbortSignal;
  owner: string | null;
} & (
  | { media: HTMLMediaElement; baseMs?: number; controls?: LocalControls }
  | { snapshot: () => PlayerSnapshot | null; controls: LocalControls }
);

function transport(controls: LocalControls): PlayerTransport {
  const queue = controls.queue?.();
  return queue ? { kind: "queue", previous: !!queue.previous, next: !!queue.next } : { kind: "single" };
}

async function apply(controls: LocalControls, action: PlayerAction) {
  switch (action.kind) {
    case "play": return controls.play();
    case "pause": return controls.pause();
    case "seek": return controls.seek(action.position_ms);
    case "previous":
    case "next": {
      const step = controls.queue?.()?.[action.kind];
      if (!step) throw new Error("Queue changed");
      return step();
    }
    case "release": {
      if (!controls.release) throw new Error("Queue cannot be moved");
      return controls.release();
    }
  }
}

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
  useServerEvent((event) => {
    if (event.type === "player_command_pending") notify.current?.();
  }, () => notify.current?.());

  return useCallback((source: PlayerSource) => {
    const { sessionId, signal, owner } = source;
    if (!owner || signal.aborted) return;
    const controls: LocalControls = "media" in source ? source.controls ?? {
      play: () => source.media.play(),
      pause: () => source.media.pause(),
      seek: (positionMs) => seekMediaMs(source.media, positionMs),
    } : source.controls;
    let dispatched: string | undefined;
    let acknowledgement: PlayerAcknowledgement | undefined;
    let sequence = 0;
    let visible = false;
    let unavailable = false;
    let away = false;
    let pending: number | undefined;
    const snapshot = () => signal.aborted || away || !enabled.current ? null
      : "media" in source ? mediaSnapshot(source.media, source.baseMs) : source.snapshot();
    const publish = () => {
      window.clearTimeout(pending);
      pending = undefined;
      if (unavailable || owner !== progressOwner()) return;
      const playback = snapshot();
      if (playback && !Number.isSafeInteger(playback.position_ms)) return;
      if (!visible && !playback) return;
      visible = Boolean(playback);
      const pausedQueue = playback?.state === "paused" ? controls.pausedQueue?.() ?? null : null;
      const report = {
        sequence: ++sequence,
        playback,
        transport: playback ? transport(controls) : null,
        acknowledgement,
        paused_queue: pausedQueue,
      };
      const controller = new AbortController();
      const timeout = window.setTimeout(() => controller.abort(), 8000);
      const sent = Date.now();
      const started = performance.now();
      void prismClient.reportPlayer(sessionId, report, { signal: controller.signal, keepalive: !playback })
        .then(async (command) => {
          if (report.sequence === sequence && report.paused_queue && playback?.state === "paused"
            && !controller.signal.aborted && !unavailable && owner === progressOwner() && snapshot()) {
            controls.reportAccepted?.(sessionId);
          }
          if (!command || command.revision === dispatched || report.sequence !== sequence || !playback
            || controller.signal.aborted || unavailable || owner !== progressOwner() || !snapshot()
            || Math.max(Date.now() - sent, performance.now() - started) >= command.expires_in_ms) return;
          dispatched = command.revision;
          const applied = await apply(controls, command.action).then(() => true, () => false);
          if (signal.aborted || command.revision !== dispatched || owner !== progressOwner()) return;
          acknowledgement = { revision: command.revision, applied };
          changed();
        })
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
