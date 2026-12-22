/**
 * The browser's Media Session: what Safari hands to AirPlay receivers, Control Center and the
 * macOS Now Playing widget, and what Chrome shows in its media hub. The iOS and Android shells
 * publish the same details natively instead (`updateNowPlaying`), so this stays off there.
 */
import type { RemoteCommandTarget } from "@prism/mobile-native";
import { mediaDurationMs, mediaPositionMs, seekMediaMs, type WatchPartySyncController } from "@prism/player";
import { listenForDesktopCommands } from "./desktopBridge";

type VideoControls = Pick<WatchPartySyncController, "requestPlay" | "requestPause" | "requestSeek">;
export type VideoTransport = "solo" | "blocked" | VideoControls;

export function videoMediaSessionTarget(
  media: Pick<HTMLVideoElement, "src" | "currentTime" | "duration" | "paused" | "play" | "pause">,
  transport: VideoTransport,
): RemoteCommandTarget {
  const controls = transport === "solo" ? {
    requestPlay: () => void media.play().catch(() => {}),
    requestPause: () => media.pause(),
    requestSeek: (positionMs: number) => seekMediaMs(media, positionMs),
  } : transport === "blocked" ? null : transport;
  return videoCommands({
    get playing() { return !media.paused; },
    get positionMs() { return mediaPositionMs(media); },
    get durationMs() { return mediaDurationMs(media); },
  }, controls);
}

export function videoCommands(
  clock: Pick<MediaSessionInfo, "playing" | "positionMs" | "durationMs">,
  controls: VideoControls | null,
): RemoteCommandTarget {
  const play = () => controls?.requestPlay();
  const pause = () => controls?.requestPause();
  const seekTo = (positionMs: number) => {
    if (!Number.isFinite(positionMs)) return;
    controls?.requestSeek(Math.max(0, Math.min(positionMs, clock.durationMs ?? positionMs)));
  };
  return {
    play, pause, seekTo,
    toggle: () => clock.playing ? pause() : play(),
    stop: pause,
    seekBy: (deltaMs) => seekTo(clock.positionMs + deltaMs),
    next: () => {},
    previous: () => {},
  };
}

export interface MediaSessionInfo {
  title: string;
  artist: string | null;
  album: string | null;
  artworkUrl: string | null;
  playing: boolean;
  durationMs: number | null;
  positionMs: number;
  playbackRate: number;
}

/** Just what this module uses of `navigator.mediaSession`, so tests can pass a stand-in. */
export interface MediaSessionLike {
  metadata: unknown;
  playbackState: "none" | "paused" | "playing";
  setActionHandler(action: string, handler: ((details: { seekTime?: number; seekOffset?: number }) => void) | null): void;
  setPositionState?(state: { duration: number; position: number; playbackRate: number }): void;
}

type MetadataCtor = new (init: { title: string; artist?: string; album?: string; artwork?: { src: string }[] }) => unknown;

function browserSession(): { session: MediaSessionLike; Metadata: MetadataCtor } | null {
  if (typeof navigator === "undefined" || typeof window === "undefined") return null;
  if (window.__PRISM_PLATFORM__?.runtime === "mobile") return null;
  const session = (navigator as Navigator & { mediaSession?: MediaSessionLike }).mediaSession;
  const Metadata = (window as unknown as { MediaMetadata?: MetadataCtor }).MediaMetadata;
  return session && Metadata ? { session, Metadata } : null;
}

/** Publishes `info` (or clears it with null). */
export function publishMediaSession(info: MediaSessionInfo | null, env = browserSession()): void {
  if (!env) return;
  const { session, Metadata } = env;
  if (!info) {
    session.metadata = null;
    session.playbackState = "none";
    return;
  }
  session.metadata = new Metadata({
    title: info.title,
    artist: info.artist ?? undefined,
    album: info.album ?? undefined,
    artwork: info.artworkUrl ? [{ src: info.artworkUrl }] : [],
  });
  session.playbackState = info.playing ? "playing" : "paused";
  const duration = (info.durationMs ?? 0) / 1000;
  if (duration > 0 && session.setPositionState) {
    try {
      session.setPositionState({
        duration,
        position: Math.min(duration, Math.max(0, info.positionMs / 1000)),
        playbackRate: info.playbackRate > 0 ? info.playbackRate : 1,
      });
    } catch {
      // Some engines reject a position past a duration they computed themselves.
    }
  }
}

/** Routes the session's buttons (and the receiver's remote) to the player. */
export function installMediaSessionHandlers(target: RemoteCommandTarget, env = browserSession()) {
  const stopDesktop = listenForDesktopCommands(target);
  if (!env) return stopDesktop;
  const installed: string[] = [];
  let active = true;
  const set = (action: string, fn: (d: { seekTime?: number; seekOffset?: number }) => void) => {
    try {
      env.session.setActionHandler(action, (details) => {
        if (active) fn(details);
      });
      installed.push(action);
    } catch {
      // The browser doesn't know this action.
    }
  };
  set("play", () => target.play());
  set("pause", () => target.pause());
  set("stop", () => target.stop());
  set("nexttrack", () => target.next());
  set("previoustrack", () => target.previous());
  set("seekforward", (d) => target.seekBy((d.seekOffset ?? 30) * 1000));
  set("seekbackward", (d) => target.seekBy(-(d.seekOffset ?? 15) * 1000));
  set("seekto", (d) => {
    if (typeof d.seekTime === "number" && Number.isFinite(d.seekTime)) target.seekTo(Math.max(0, d.seekTime * 1000));
  });
  return () => {
    active = false;
    stopDesktop?.();
    for (const action of installed) env.session.setActionHandler(action, null);
  };
}
