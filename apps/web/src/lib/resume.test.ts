import { beforeEach, describe, expect, it } from "vitest";
import type { ProgressDto } from "@prism/api-client";
import type { AudioQueueItem } from "@prism/player";
import { useAudioStore } from "./audioStore";
import { resumeAtMs, resumeShare } from "./resume";

const progress = (position_ms: number, completed: boolean, percent_complete = 0.5): ProgressDto => ({
  position_ms,
  percent_complete,
  completed,
  playback_rate: 1,
  play_count: completed ? 1 : 0,
  stale: false,
});

describe("resumeAtMs", () => {
  it("resumes an unfinished title, even close to its end", () => {
    expect(resumeAtMs({ progress: progress(61_000, false) })).toBe(61_000);
    // An hour is left of a 20-hour book.
    const book = { progress: progress(69_120_000, false, 0.96) };
    expect(resumeAtMs(book)).toBe(69_120_000);
    expect(resumeShare(book)).toBe(0.96);
  });

  it("starts a finished or untouched title from the top", () => {
    const film = { progress: progress(6_700_000, true, 0.93) };
    expect(resumeAtMs(film)).toBe(0);
    expect(resumeShare(film)).toBe(0);
    expect(resumeAtMs({ progress: null })).toBe(0);
    expect(resumeAtMs({})).toBe(0);
  });
});

describe("finishing an entry in the queue", () => {
  const episode = (id: string, startPositionMs = 0): AudioQueueItem => ({
    id, title: id, itemKind: "podcast_episode", durationMs: 1_800_000, startPositionMs,
  });
  const audio = () => useAudioStore.getState();

  beforeEach(() => useAudioStore.setState(useAudioStore.getInitialState(), true));

  it("goes on to the next one, where that was left", () => {
    audio().playQueue([episode("one", 600_000), episode("two", 90_000)]);
    audio().finish();
    expect(audio()).toMatchObject({ currentIndex: 1, positionMs: 90_000, isPlaying: true });
    audio().selectIndex(0);
    expect(audio()).toMatchObject({ currentIndex: 0, positionMs: 0, isPlaying: true });
  });

  it("waits at the top of the last one", () => {
    audio().playQueue([episode("one", 600_000)]);
    audio().setPositionMs(1_800_000);
    audio().finish();
    expect(audio()).toMatchObject({ currentIndex: 0, positionMs: 0, isPlaying: false });
  });
});
