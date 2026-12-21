/**
 * The CAF wiring of Prism's Cast receiver, kept free of the DOM and service worker so tests can
 * drive it with a stubbed `cast.framework`.
 */
import {
  PRISM_CAST_NAMESPACE,
  resolveCastSource,
  type ResolveDeps,
  type ReceiverMode,
  type ReceiverStatusMessage,
} from "./resolve";

export interface CafMedia {
  contentId: string;
  contentUrl?: string;
  contentType?: string;
  customData?: Record<string, unknown> | null;
}
export interface CafLoadRequest {
  media: CafMedia;
  currentTime?: number;
  autoplay?: boolean;
  customData?: Record<string, unknown> | null;
}
export interface CafPlayerManager {
  setMessageInterceptor(type: string, fn: (req: CafLoadRequest) => Promise<CafLoadRequest | null> | CafLoadRequest | null): void;
  addEventListener(type: string, fn: (event: { detailedErrorCode?: number; endedReason?: string }) => void): void;
  getCurrentTimeSec(): number;
  getPlayerState(): string;
  load(req: CafLoadRequest): Promise<void>;
}
export interface CafContext {
  getPlayerManager(): CafPlayerManager;
  start(opts?: { customNamespaces?: Record<string, string> }): void;
  sendCustomMessage(namespace: string, senderId: string | undefined, message: unknown): void;
}
export interface CafNamespace {
  framework: {
    CastReceiverContext: { getInstance(): CafContext };
    messages: { MessageType: { LOAD: string }; PlayerState: { PAUSED: string; PLAYING: string } };
    events: {
      EventType: { ERROR: string; REQUEST_STOP: string; MEDIA_FINISHED: string };
      EndedReason: { END_OF_STREAM: string; STOPPED: string; SENDER_STOPPED?: string };
    };
    system: { MessageType: { JSON: string } };
  };
}

export interface ReceiverDeps extends ResolveDeps {
  /** Puts the status on the TV screen. */
  show(mode: ReceiverMode | "error", note: string | null): void;
}

/** Hooks LOAD and ERROR on the CAF player and starts the receiver context. */
export function startReceiver(cast: CafNamespace, deps: ReceiverDeps): void {
  const fw = cast.framework;
  const ctx = fw.CastReceiverContext.getInstance();
  const player = ctx.getPlayerManager();
  let sequence = 0;
  let current: {
    id: number; request: CafLoadRequest; lifetime: AbortController; mode: ReceiverMode | "loading";
  } | null = null;

  const stop = () => {
    current?.lifetime.abort();
    current = null;
  };
  player.addEventListener(fw.events.EventType.REQUEST_STOP, stop);
  player.addEventListener(fw.events.EventType.MEDIA_FINISHED, ({ endedReason }) => {
    const { END_OF_STREAM, STOPPED, SENDER_STOPPED } = fw.events.EndedReason;
    if (endedReason && [END_OF_STREAM, STOPPED, SENDER_STOPPED].includes(endedReason)) stop();
  });

  const report = (mode: ReceiverMode | "error", note: string | null) => {
    deps.show(mode, note);
    const msg: ReceiverStatusMessage = { type: "status", mode, note };
    try {
      ctx.sendCustomMessage(PRISM_CAST_NAMESPACE, undefined, msg);
    } catch {
      // No sender connected right now; the status is on screen.
    }
  };

  player.setMessageInterceptor(fw.messages.MessageType.LOAD, async (request) => {
    const workerUrl = request.media.contentId;
    const retryId = request.customData?.prismFallback;
    if (retryId !== undefined) {
      if (!current || current.id !== retryId || current.mode !== "worker" || current.request.media.contentId !== workerUrl) return null;
      request.media.contentUrl = workerUrl;
      return request;
    }
    stop();
    const lifetime = new AbortController();
    current = { id: ++sequence, request, lifetime, mode: "loading" };
    const resolved = await resolveCastSource(workerUrl, deps, lifetime);
    if (current?.lifetime !== lifetime) return null;
    request.media.contentUrl = resolved.url;
    current.mode = resolved.mode;
    report(resolved.mode, resolved.note);
    return request;
  });

  player.addEventListener(fw.events.EventType.ERROR, ({ detailedErrorCode }) => {
    if (!current || current.mode === "loading") return;
    const code = detailedErrorCode ? ` (CAF ${detailedErrorCode})` : "";
    if (current.mode !== "worker") {
      const { request, id, lifetime } = current;
      const position = player.getCurrentTimeSec();
      const state = player.getPlayerState();
      const { PAUSED, PLAYING } = fw.messages.PlayerState;
      current.mode = "worker";
      lifetime.abort();
      const retry: CafLoadRequest = {
        ...request,
        currentTime: Number.isFinite(position) && position > 0 ? position : request.currentTime,
        autoplay: state === PAUSED || state === PLAYING ? state === PLAYING : request.autoplay,
        media: { ...request.media, contentUrl: request.media.contentId },
        customData: { ...request.customData, prismFallback: id },
      };
      report("worker", `The direct copy failed to play${code}; switched to the server stream`);
      void player.load(retry).catch(() => {
        if (current?.id !== id) return;
        stop();
        report("error", "The server stream failed to play");
      });
      return;
    }
    stop();
    report("error", `Playback failed${code}`);
  });

  ctx.start({ customNamespaces: { [PRISM_CAST_NAMESPACE]: fw.system.MessageType.JSON } });
}
