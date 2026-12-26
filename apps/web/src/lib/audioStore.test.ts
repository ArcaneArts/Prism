import { afterEach, describe, expect, it, vi } from "vitest";
import type { AudioQueueItem } from "@prism/player";
import { useAudioStore } from "./audioStore";

const song = (id: string): AudioQueueItem => ({ id, title: id, itemKind: "track", durationMs: 1000 });
const songs = ["one", "two", "three", "four"].map(song);

describe("the next song", () => {
  afterEach(() => vi.restoreAllMocks());

  it("is the one the player opened early, even when shuffled", () => {
    const random = vi.spyOn(Math, "random").mockReturnValue(0.5);
    useAudioStore.setState({ queue: songs, currentIndex: 0, shuffle: true, repeat: "off", isPlaying: true });
    const { upNext, next } = useAudioStore.getState();
    const early = upNext();
    expect(early).toBe(2);
    random.mockReturnValue(0);
    expect(upNext()).toBe(early);
    next();
    expect(useAudioStore.getState().currentIndex).toBe(early);
    expect(upNext()).toBe(3);
  });

  it("is chosen again when the queue or its order changes", () => {
    useAudioStore.setState({ queue: songs, currentIndex: 3, shuffle: false, repeat: "off" });
    const { upNext } = useAudioStore.getState();
    expect(upNext()).toBeNull();
    useAudioStore.setState({ repeat: "all" });
    expect(upNext()).toBe(0);
    useAudioStore.setState({ queue: [...songs, song("five")] });
    expect(upNext()).toBe(4);
  });
});
