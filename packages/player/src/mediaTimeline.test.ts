import { describe, expect, it } from "vitest";
import { bindNativeHlsTimeline, mediaDurationMs, mediaPositionMs, mediaStartMs, seekMediaMs } from "./mediaTimeline";

function conversion() {
  const controller = new AbortController();
  const requests: number[] = [];
  const media = Object.assign(new EventTarget(), {
    src: "local.m3u8",
    duration: Infinity,
    currentTime: 6,
    seekable: {
      length: 2,
      start: (index: number) => index === 0 ? 0 : 5,
      end: (index: number): number => index === 0 ? 3 : 8,
    },
  });
  bindNativeHlsTimeline(media, {
    startMs: 6000, durationMs: 24000, targetMs: 7330, signal: controller.signal,
    reopen: (positionMs) => requests.push(positionMs),
  });
  return { media, controller, requests };
}

describe("native HLS file clock", () => {
  it("lands after a copied keyframe once and keeps the file duration when the playlist ends", () => {
    const { media } = conversion();
    expect(mediaStartMs(media)).toBe(6000);
    expect(mediaPositionMs(media)).toBe(7330);
    expect(mediaDurationMs(media)).toBe(24000);
    media.dispatchEvent(new Event("canplay"));
    expect(media.currentTime).toBe(1.33);
    media.currentTime = 2.5;
    media.duration = 18.02;
    media.dispatchEvent(new Event("canplay"));
    expect(mediaPositionMs(media)).toBe(8500);
    expect(mediaDurationMs(media)).toBe(24000);
  });

  it("seeks within generated ranges and replaces the stream for gaps, rewind and the live edge", () => {
    const { media, requests } = conversion();
    seekMediaMs(media, 11600);
    media.dispatchEvent(new Event("canplay"));
    expect(media.currentTime).toBe(5.6);
    seekMediaMs(media, 10000);
    seekMediaMs(media, 3000);
    seekMediaMs(media, 14000);
    media.seekable.end = () => Infinity;
    seekMediaMs(media, 19500);
    media.seekable.length = 0;
    seekMediaMs(media, 26000);
    expect(requests).toEqual([10000, 3000, 14000, 19500, 24000]);
    expect(media.currentTime).toBe(5.6);
  });

  it("does not offset a receiver link or a later direct source on the same element", () => {
    const { media, requests, controller } = conversion();
    media.dispatchEvent(new Event("canplay"));
    media.src = "receiver.mp4";
    expect(mediaStartMs(media)).toBe(0);
    seekMediaMs(media, 13500);
    expect(media.currentTime).toBe(13.5);
    expect(mediaPositionMs(media)).toBe(13500);
    expect(mediaDurationMs(media)).toBeNull();
    media.src = "local.m3u8";
    seekMediaMs(media, 13500);
    expect(media.currentTime).toBe(7.5);
    controller.abort();
    expect(mediaStartMs(media)).toBe(0);
    media.duration = 12;
    expect(mediaPositionMs(media)).toBe(7500);
    expect(mediaDurationMs(media)).toBe(12000);
    expect(requests).toEqual([]);
  });
});
