import { useEffect, useState } from "react";
import { PrismApiError, type WatchPartyRoomDto } from "@prism/api-client";
import {
  WatchPartySyncController,
  htmlMediaAdapter,
  type WatchPartyServerMessage,
  type WatchPartySnapshot,
  type WatchPartyStateDto,
} from "@prism/player";
import { prismClient } from "./store";

const TICK_MS = 50;
const SILENCE_MS = 12_000;

export type WatchPartyConnection =
  | { kind: "connecting" | "reconnecting" }
  | { kind: "closed"; reason: string }
  | {
      kind: "live";
      controller: WatchPartySyncController;
      snapshot: WatchPartySnapshot & { room: WatchPartyRoomDto; state: WatchPartyStateDto };
    };

export function useWatchParty(
  room: WatchPartyRoomDto | null,
  video: HTMLVideoElement | null,
): WatchPartyConnection {
  const [connection, setConnection] = useState<WatchPartyConnection>({ kind: "connecting" });

  useEffect(() => {
    if (!room || !video) {
      setConnection({ kind: "connecting" });
      return;
    }
    const scope = prismClient.profileSignal;
    let stopped = false;
    let attempts = 0;
    let retryTimer: number | undefined;
    let disconnect: (() => void) | null = null;
    let diagnosis: AbortController | null = null;

    const stop = () => {
      stopped = true;
      window.clearTimeout(retryTimer);
      diagnosis?.abort();
      disconnect?.();
      scope.removeEventListener("abort", onProfileChange);
    };
    const end = (reason: string) => {
      stop();
      setConnection({ kind: "closed", reason });
    };
    const onProfileChange = () => end("Your profile changed.");

    const diagnoseHandshake = async () => {
      if (diagnosis) return;
      const request = new AbortController();
      diagnosis = request;
      const timeout = window.setTimeout(() => request.abort(), SILENCE_MS);
      try {
        await prismClient.getWatchParty(room.id, request.signal);
      } catch (error) {
        if (!request.signal.aborted && error instanceof PrismApiError && [403, 404].includes(error.status)) {
          end("This room is no longer available to your profile.");
        }
      } finally {
        window.clearTimeout(timeout);
        diagnosis = null;
      }
    };

    const connect = () => {
      if (stopped) return;
      const url = prismClient.watchPartySocketUrl(room);
      if (!url) return end("Sign in again to join the room.");
      const socket = new WebSocket(url);
      let welcomed = false;
      let lastFrame = performance.now();
      const controller = new WatchPartySyncController({
        media: htmlMediaAdapter(video),
        send: (message) => {
          if (disconnect === detach && socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(message));
        },
        onChange: (snapshot) => {
          if (disconnect !== detach) return;
          if (snapshot.closed !== null) return end(snapshot.closed);
          const { room, state } = snapshot;
          if (room && state) setConnection({ kind: "live", controller, snapshot: { ...snapshot, room, state } });
        },
      });
      const onEnded = () => controller.notifyEnded();
      const detach = () => {
        disconnect = null;
        window.clearInterval(ticker);
        video.removeEventListener("ended", onEnded);
        controller.close("Disconnected");
        socket.close();
      };
      const lost = () => {
        if (disconnect !== detach) return;
        detach();
        setConnection({ kind: "reconnecting" });
        if (!welcomed) void diagnoseHandshake();
        attempts += 1;
        retryTimer = window.setTimeout(connect, Math.min(5000, 250 * 2 ** attempts));
      };
      disconnect = detach;
      const ticker = window.setInterval(() => {
        if (performance.now() - lastFrame >= SILENCE_MS) lost();
        else if (welcomed) controller.tick();
      }, TICK_MS);
      socket.onmessage = (event) => {
        if (disconnect !== detach) return;
        let message: WatchPartyServerMessage;
        try {
          message = JSON.parse(String(event.data));
        } catch {
          return;
        }
        if (!welcomed && message.type !== "closed") {
          if (message.type !== "welcome" || message.room.id !== room.id) return;
          welcomed = true;
          attempts = 0;
          diagnosis?.abort();
          video.addEventListener("ended", onEnded);
        }
        lastFrame = performance.now();
        controller.handleServerMessage(message);
      };
      socket.onclose = lost;
    };

    video.pause();
    video.playbackRate = 1;
    setConnection({ kind: "connecting" });
    scope.addEventListener("abort", onProfileChange, { once: true });
    connect();
    return stop;
  }, [room, video]);

  return connection;
}
