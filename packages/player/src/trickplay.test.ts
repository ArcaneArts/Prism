import { describe, expect, it } from "vitest";
import { findTrickplayCue, parseTrickplayVtt } from "./trickplay";

describe("trickplay WebVTT parser", () => {
  it("parses HH:MM:SS.mmm and MM:SS.mmm cues with #xywh coordinates", () => {
    const vtt = [
      "WEBVTT",
      "",
      "00:00:00.000 --> 00:00:05.000",
      "/api/v1/artifacts/abc#xywh=0,0,160,90",
      "",
      "00:05.000 --> 00:10.000",
      "/api/v1/artifacts/abc#xywh=160,0,160,90",
      "",
      "00:00:10.000 --> 00:00:12.500",
      "/api/v1/artifacts/abc#xywh=320,90,160,90",
    ].join("\n");

    const cues = parseTrickplayVtt(vtt, (u) => `http://127.0.0.1:8420${u}`);
    expect(cues).toHaveLength(3);
    expect(cues[0]).toEqual({
      startMs: 0,
      endMs: 5000,
      spriteUrl: "http://127.0.0.1:8420/api/v1/artifacts/abc",
      x: 0,
      y: 0,
      w: 160,
      h: 90,
    });
    expect(cues[2]?.x).toBe(320);
    expect(cues[2]?.y).toBe(90);

    expect(findTrickplayCue(cues, 0)?.x).toBe(0);
    expect(findTrickplayCue(cues, 4999)?.x).toBe(0);
    expect(findTrickplayCue(cues, 5000)?.x).toBe(160);
    expect(findTrickplayCue(cues, 11_200)?.x).toBe(320);
    // Clamps cleanly at the end of the timeline
    expect(findTrickplayCue(cues, 99_000)?.x).toBe(320);
    expect(findTrickplayCue([], 1000)).toBeNull();
  });
});
