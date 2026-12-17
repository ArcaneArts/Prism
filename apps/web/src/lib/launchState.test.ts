import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AudioQueueItem } from "@prism/player";
import {
  fitLaunchState,
  launchOwner,
  loadLocalLaunch,
  pagesToKeep,
  readLaunchState,
  reopenAt,
  saveLocalLaunch,
  type LaunchState,
} from "./launchState";

const track = (n: number): AudioQueueItem => ({
  id: `track-${n}`,
  title: `Track ${n} with a reasonably long title to take some room`,
  authorOrArtist: "Some Artist",
  itemKind: "track",
  posterArtifactId: "00000000-0000-0000-0000-000000000000",
  durationMs: 200_000,
});

const state = (over: Partial<LaunchState> = {}): LaunchState => ({
  v: 1,
  mode: "listen",
  section: "playlists",
  pages: [{ kind: "item", id: "album-1" }],
  open: { kind: "video", itemId: "movie-1", title: "Movie", positionMs: 61_000, playing: true },
  audio: { queue: [track(0), track(1)], currentIndex: 1, positionMs: 30_000, shuffle: false, repeat: "off", playbackRate: 1, playing: false },
  savedAt: "2026-12-01T10:00:00.000Z",
  ...over,
});

describe("launch state", () => {
  let store: Map<string, string>;
  beforeEach(() => {
    store = new Map();
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("reopens a playing spot five seconds back and a paused one where it was", () => {
    expect(reopenAt(61_000, true)).toBe(56_000);
    expect(reopenAt(61_000, false)).toBe(61_000);
    expect(reopenAt(3_000, true)).toBe(0);
  });

  it("keeps pages without the summaries they were opened with", () => {
    const pages = pagesToKeep([
      { kind: "item", id: "a", seed: { id: "a" } as never },
      { kind: "artist", name: "Band", libraryId: null, seed: { name: "Band" } as never },
      { kind: "me" },
    ]);
    expect(pages).toEqual([{ kind: "item", id: "a" }, { kind: "artist", name: "Band", libraryId: null }, { kind: "me" }]);
  });

  it("is kept per profile", () => {
    const main = launchOwner("https://prism.test", "u1", null);
    const kids = launchOwner("https://prism.test", "u1", "p-kids");
    saveLocalLaunch(main, state());
    expect(loadLocalLaunch(main)).toEqual(state());
    expect(loadLocalLaunch(kids)).toBeNull();
  });

  it("drops what it can't trust and keeps the rest", () => {
    expect(readLaunchState(null)).toBeNull();
    expect(readLaunchState({ ...state(), v: 2 })).toBeNull();
    expect(readLaunchState({ ...state(), mode: "nowhere" })).toBeNull();
    const read = readLaunchState({
      ...state(),
      section: "gone",
      pages: [{ kind: "item", id: "ok" }, { kind: "item" }, { kind: "weird", id: "x" }, "junk"],
      open: { kind: "video", itemId: "" },
      audio: { queue: [track(0)], currentIndex: 4, positionMs: 1 },
      savedAt: "not a date",
    });
    expect(read).toEqual({
      ...state(),
      section: "music",
      pages: [{ kind: "item", id: "ok" }],
      open: null,
      audio: null,
      savedAt: new Date(0).toISOString(),
    });
    // Older saves without `playing` rewind as if they were playing.
    const older = readLaunchState({ ...state(), open: { kind: "book", itemId: "b1", title: "Book" }, audio: { ...state().audio, playing: undefined } });
    expect(older?.open).toEqual({ kind: "book", itemId: "b1", title: "Book" });
    expect(older?.audio?.playing).toBe(true);
  });

  it("cuts a long queue down around the current entry to fit the worker's limit", () => {
    const queue = Array.from({ length: 2000 }, (_, i) => track(i));
    const big = state({ audio: { ...state().audio!, queue, currentIndex: 1500 } });
    const fitted = fitLaunchState(big);
    expect(JSON.stringify(fitted).length).toBeLessThanOrEqual(60_000);
    const audio = fitted.audio!;
    expect(audio.queue.length).toBeGreaterThan(50);
    expect(audio.queue[audio.currentIndex]!.id).toBe("track-1500");
    expect(fitLaunchState(state())).toEqual(state());
  });
});
