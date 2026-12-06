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
  customData?: Record<string, unknown> | null;
}
export interface CafPlayerManager {
  setMessageInterceptor(type: string, fn: (req: CafLoadRequest) => Promise<CafLoadRequest | null> | CafLoadRequest | null): void;
  addEventListener(type: string, fn: (e: { detailedErrorCode?: number; error?: unknown }) => void): void;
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
    messages: { MessageType: { LOAD: string } };
    events: { EventType: { ERROR: string; PLAYING: string } };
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
  let current: { request: CafLoadRequest; workerUrl: string; mode: ReceiverMode; fellBack: boolean } | null = null;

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
    if (request.customData?.prismFallback) {
      request.media.contentUrl = workerUrl;
      return request;
    }
    const resolved = await resolveCastSource(workerUrl, deps);
    request.media.contentUrl = resolved.url;
    current = { request, workerUrl, mode: resolved.mode, fellBack: false };
    report(resolved.mode, resolved.note);
    return request;
  });

  player.addEventListener(fw.events.EventType.ERROR, (e) => {
    const code = e.detailedErrorCode ? ` (CAF ${e.detailedErrorCode})` : "";
    if (current && current.mode !== "worker" && !current.fellBack) {
      // The direct copy wouldn't play here: retry once from the worker stream.
      current.fellBack = true;
      const retry: CafLoadRequest = {
        ...current.request,
        media: { ...current.request.media, contentUrl: current.workerUrl },
        customData: { ...(current.request.customData ?? {}), prismFallback: true },
      };
      report("worker", `The direct copy failed to play${code}; switched to the server stream`);
      void player.load(retry);
      return;
    }
    report("error", `Playback failed${code}`);
  });

  ctx.start({ customNamespaces: { [PRISM_CAST_NAMESPACE]: fw.system.MessageType.JSON } });
}
