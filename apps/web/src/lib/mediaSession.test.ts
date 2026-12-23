import { afterEach, describe, expect, it, vi } from "vitest";
import type { RemoteCommandTarget } from "@prism/mobile-native";
import { bindNativeHlsTimeline } from "@prism/player";
import { installMediaSessionHandlers, publishMediaSession, videoMediaSessionTarget, type MediaSessionLike } from "./mediaSession";

class Metadata {
  constructor(public init: unknown) {}
}

function stubSession() {
  const handlers = new Map<string, (d: { seekTime?: number; seekOffset?: number }) => void>();
  const session: MediaSessionLike & { positions: unknown[] } = {
    metadata: null,
    playbackState: "none",
    positions: [],
    setActionHandler: (a, fn) => {
      if (fn) handlers.set(a, fn);
      else handlers.delete(a);
    },
    setPositionState(s) {
      session.positions.push(s);
    },
  };
  return { env: { session, Metadata }, session, handlers };
}

const INFO = {
  title: "Orbiting Home",
  artist: "Solar Winds",
  album: "Apogee",
  artworkUrl: "http://w/api/v1/artifacts/a1",
  playing: true,
  durationMs: 200_000,
  positionMs: 30_000,
  playbackRate: 1.25,
};

describe("publishMediaSession", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("publishes title, artist, album, artwork, state and position", () => {
    const { env, session } = stubSession();
    publishMediaSession(INFO, env);
    expect((session.metadata as Metadata).init).toEqual({
      title: "Orbiting Home",
      artist: "Solar Winds",
      album: "Apogee",
      artwork: [{ src: "http://w/api/v1/artifacts/a1" }],
    });
    expect(session.playbackState).toBe("playing");
    expect(session.positions).toEqual([{ duration: 200, position: 30, playbackRate: 1.25 }]);
  });

  it("clears with null and skips the position without a duration", () => {
    const { env, session } = stubSession();
    publishMediaSession({ ...INFO, durationMs: null, artworkUrl: null, playing: false }, env);
    expect((session.metadata as Metadata).init).toMatchObject({ artwork: [] });
    expect(session.playbackState).toBe("paused");
    expect(session.positions).toEqual([]);
    publishMediaSession(null, env);
    expect(session.metadata).toBeNull();
    expect(session.playbackState).toBe("none");
  });

  it("stays off in the mobile shells, which publish natively", () => {
    const { session } = stubSession();
    vi.stubGlobal("navigator", { mediaSession: session });
    vi.stubGlobal("window", { __PRISM_PLATFORM__: { runtime: "mobile" }, MediaMetadata: Metadata });
    publishMediaSession(INFO);
    expect(session.metadata).toBeNull();
    vi.stubGlobal("window", { __PRISM_PLATFORM__: { runtime: "web" }, MediaMetadata: Metadata });
    publishMediaSession(INFO);
    expect(session.metadata).not.toBeNull();
  });
});

describe("videoMediaSessionTarget", () => {
  afterEach(() => vi.unstubAllGlobals());

  function video() {
    return Object.assign(new EventTarget(), {
      src: "video.m3u8", currentTime: 2, duration: 8, paused: true,
      play: vi.fn(async () => {}), pause: vi.fn(),
      seekable: { length: 1, start: () => 0, end: () => 8 },
      buffered: { length: 1, start: () => 0, end: () => 8 },
    });
  }

  it("sends file positions to the room without seeking or reopening a local HLS window", () => {
    const media = video();
    const reopen = vi.fn();
    bindNativeHlsTimeline(media, {
      startMs: 20_000, durationMs: 90_000, targetMs: 22_000, reopen, signal: new AbortController().signal,
    });
    media.dispatchEvent(new Event("canplay"));
    const room = { requestPlay: vi.fn(), requestPause: vi.fn(), requestSeek: vi.fn() };
    const target = videoMediaSessionTarget(media, room);
    target.toggle();
    target.seekBy(15_000);
    target.seekBy(-30_000);
    target.seekTo(99_000);
    target.seekTo(NaN);
    target.seekBy(Infinity);
    target.stop();
    expect(room.requestPlay).toHaveBeenCalledOnce();
    expect(room.requestPause).toHaveBeenCalledOnce();
    expect(room.requestSeek.mock.calls).toEqual([[37_000], [0], [90_000]]);
    expect(media.currentTime).toBe(2);
    expect(reopen).not.toHaveBeenCalled();
    expect(media.play).not.toHaveBeenCalled();
    expect(media.pause).not.toHaveBeenCalled();
  });

  it("routes desktop keys through room permissions even without a browser Media Session", () => {
    const shell = Object.assign(new EventTarget(), { __PRISM_PLATFORM__: { runtime: "desktop" } });
    vi.stubGlobal("window", shell);
    const send = (detail: unknown) => shell.dispatchEvent(new CustomEvent("prism:media-key", { detail }));
    const media = video();
    const room = { requestPlay: vi.fn(), requestPause: vi.fn(), requestSeek: vi.fn() };
    const release = installMediaSessionHandlers(videoMediaSessionTarget(media, room), null);
    send({ action: "toggle" });
    send({ action: "seekBy", deltaMs: -500 });
    send({ action: "seek", positionMs: "2500" });
    send({ action: "seekBy", deltaMs: Infinity });
    send({ action: "stop" });
    release?.();
    send({ action: "play" });
    expect(room.requestPlay).toHaveBeenCalledOnce();
    expect(room.requestSeek.mock.calls).toEqual([[1500]]);
    expect(room.requestPause).toHaveBeenCalledOnce();
    const reconnecting = installMediaSessionHandlers(videoMediaSessionTarget(media, "blocked"), null);
    send({ action: "play" });
    send({ action: "seek", positionMs: 4000 });
    expect(media.play).not.toHaveBeenCalled();
    expect(media.currentTime).toBe(2);
    expect(room.requestPlay).toHaveBeenCalledOnce();
    expect(room.requestSeek).toHaveBeenCalledOnce();
    reconnecting?.();
  });

  it("only drives the element in solo mode", () => {
    const media = video();
    const blocked = videoMediaSessionTarget(media, "blocked");
    blocked.play();
    blocked.pause();
    blocked.seekTo(6000);
    expect(media.currentTime).toBe(2);
    expect(media.play).not.toHaveBeenCalled();
    expect(media.pause).not.toHaveBeenCalled();
    const solo = videoMediaSessionTarget(media, "solo");
    solo.play();
    solo.seekBy(30_000);
    solo.stop();
    expect(media.currentTime).toBe(8);
    expect(media.play).toHaveBeenCalledOnce();
    expect(media.pause).toHaveBeenCalledOnce();
  });
});

describe("installMediaSessionHandlers", () => {
  it("routes the session's buttons to the player", () => {
    const { env, handlers } = stubSession();
    const calls: unknown[] = [];
    const target: RemoteCommandTarget = {
      play: () => calls.push("play"),
      pause: () => calls.push("pause"),
      toggle: () => calls.push("toggle"),
      next: () => calls.push("next"),
      previous: () => calls.push("previous"),
      seekBy: (d) => calls.push(["seekBy", d]),
      seekTo: (p) => calls.push(["seekTo", p]),
      stop: () => calls.push("stop"),
    };
    const release = installMediaSessionHandlers(target, env);
    for (const a of ["play", "pause", "nexttrack", "previoustrack", "stop"]) handlers.get(a)!({});
    handlers.get("seekforward")!({});
    handlers.get("seekbackward")!({ seekOffset: 10 });
    handlers.get("seekto")!({ seekTime: 12.5 });
    handlers.get("seekto")!({});
    const queuedPlay = handlers.get("play");
    release?.();
    expect(handlers.size).toBe(0);
    queuedPlay?.({});
    expect(calls).toEqual([
      "play",
      "pause",
      "next",
      "previous",
      "stop",
      ["seekBy", 30_000],
      ["seekBy", -10_000],
      ["seekTo", 12_500],
    ]);
  });
});
