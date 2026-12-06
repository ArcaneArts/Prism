import { afterEach, describe, expect, it, vi } from "vitest";
import type { RemoteCommandTarget } from "@prism/mobile-native";
import { installMediaSessionHandlers, publishMediaSession, type MediaSessionLike } from "./mediaSession";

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
    installMediaSessionHandlers(target, env);
    for (const a of ["play", "pause", "nexttrack", "previoustrack", "stop"]) handlers.get(a)!({});
    handlers.get("seekforward")!({});
    handlers.get("seekbackward")!({ seekOffset: 10 });
    handlers.get("seekto")!({ seekTime: 12.5 });
    handlers.get("seekto")!({});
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
