import { useEffect, useState } from "react";
import type { WatchPartyRoomDto } from "@prism/api-client";
import {
  WatchPartySyncController,
  htmlMediaAdapter,
  type WatchPartyServerMessage,
  type WatchPartySnapshot,
} from "@prism/player";
import { prismClient } from "./store";

const TICK_MS = 50;

export interface WatchPartyConnection {
  snapshot: WatchPartySnapshot | null;
  controller: WatchPartySyncController | null;
  connected: boolean;
}

/**
 * Connects to a Watch Party room's sync socket and drives `video` with a
 * {@link WatchPartySyncController}. Reconnects with backoff until the room closes or the hook
 * unmounts.
 */
export function useWatchParty(
  room: WatchPartyRoomDto | null,
  video: HTMLVideoElement | null
): WatchPartyConnection {
  const [snapshot, setSnapshot] = useState<WatchPartySnapshot | null>(null);
  const [connected, setConnected] = useState(false);
  const [controller, setController] = useState<WatchPartySyncController | null>(null);

  useEffect(() => {
    if (!room || !video) return;
    let disposed = false;
    let ws: WebSocket | null = null;
    let retryTimer: number | null = null;
    let attempts = 0;

    const controller = new WatchPartySyncController({
      media: htmlMediaAdapter(video),
      send: (msg) => {
        if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(msg));
      },
      onChange: setSnapshot,
    });
    setController(controller);

    const onEnded = () => controller.notifyEnded();
    video.addEventListener("ended", onEnded);
    const ticker = window.setInterval(() => controller.tick(), TICK_MS);

    const connect = () => {
      const url = prismClient.watchPartySocketUrl(room);
      if (!url || disposed) return;
      const socket = new WebSocket(url);
      ws = socket;
      socket.onopen = () => {
        attempts = 0;
        setConnected(true);
        controller.tick();
      };
      socket.onmessage = (ev) => {
        try {
          controller.handleServerMessage(JSON.parse(String(ev.data)) as WatchPartyServerMessage);
        } catch {
          // ignore malformed frames
        }
      };
      socket.onclose = () => {
        setConnected(false);
        if (disposed || controller.snapshot().closed) return;
        attempts += 1;
        retryTimer = window.setTimeout(connect, Math.min(5000, 250 * 2 ** attempts));
      };
    };
    connect();

    return () => {
      disposed = true;
      window.clearInterval(ticker);
      if (retryTimer !== null) window.clearTimeout(retryTimer);
      video.removeEventListener("ended", onEnded);
      ws?.close();
      setController(null);
      setSnapshot(null);
      setConnected(false);
    };
  }, [room, video]);

  return { snapshot, controller, connected };
}
