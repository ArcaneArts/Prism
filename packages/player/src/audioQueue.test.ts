import { describe, expect, it } from "vitest";
import {
  clampPlaybackRate,
  cycleRepeatMode,
  findActiveChapter,
  findActiveLyricIndex,
  formatDurationMs,
  nextIndexInQueue,
  parseLrcLyrics,
  prevIndexInQueue,
} from "./audioQueue";

describe("audioQueue, LRC lyrics & audiobook chapter timeline", () => {
  it("clamps playback speed between 0.75x and 3.0x", () => {
    expect(clampPlaybackRate(0.2)).toBe(0.75);
    expect(clampPlaybackRate(1.5)).toBe(1.5);
    expect(clampPlaybackRate(4.5)).toBe(3.0);
  });

  it("advances queue cleanly across repeat off / all / one", () => {
    const items = [
      { id: "1", title: "A", itemKind: "track" },
      { id: "2", title: "B", itemKind: "track" },
    ];
    expect(nextIndexInQueue({ items, currentIndex: 0, shuffle: false, repeat: "off" })).toBe(1);
    expect(nextIndexInQueue({ items, currentIndex: 1, shuffle: false, repeat: "off" })).toBeNull();
    expect(nextIndexInQueue({ items, currentIndex: 1, shuffle: false, repeat: "all" })).toBe(0);
    expect(nextIndexInQueue({ items, currentIndex: 1, shuffle: false, repeat: "one" })).toBe(1);
    expect(prevIndexInQueue({ items, currentIndex: 0, shuffle: false, repeat: "all" })).toBe(1);
    expect(cycleRepeatMode("off")).toBe("all");
    expect(cycleRepeatMode("all")).toBe("one");
    expect(cycleRepeatMode("one")).toBe("off");
  });

  it("parses synced .lrc lyrics and resolves active line by timestamp", () => {
    const lines = parseLrcLyrics("[00:00.00] Intro\n[00:02.50] Verse 1\n[01:05.10] Chorus");
    expect(lines).toHaveLength(3);
    expect(lines[1]?.timeMs).toBe(2500);
    expect(findActiveLyricIndex(lines, 1000)).toBe(0);
    expect(findActiveLyricIndex(lines, 3000)).toBe(1);
    expect(findActiveLyricIndex(lines, 70_000)).toBe(2);
  });

  it("resolves active multi-file audiobook chapter and formats duration", () => {
    const chapters = [
      {
        id: "c1",
        chapter_index: 0,
        title: "Ch 1",
        start_ms: 0,
        end_ms: 60_000,
        media_file_id: "f1",
        file_offset_ms: 0,
      },
      {
        id: "c2",
        chapter_index: 1,
        title: "Ch 2",
        start_ms: 60_000,
        end_ms: 140_000,
        media_file_id: "f2",
        file_offset_ms: 0,
      },
    ];
    expect(findActiveChapter(chapters, 15_000)?.title).toBe("Ch 1");
    expect(findActiveChapter(chapters, 75_000)?.title).toBe("Ch 2");
    expect(formatDurationMs(3_665_000)).toBe("1:01:05");
  });
});
