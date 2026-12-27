import { afterEach, expect, it, vi } from "vitest";
import { watchNativeHlsStart, watchWorkerFile } from "./workerStream";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function nativeStart() {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  const controller = new AbortController();
  const buffered: TimeRanges = { length: 1, start: () => 0, end: () => 16.58 };
  const media = Object.assign(new EventTarget(), {
    src: "replacement.m3u8", currentTime: 0.000003, paused: false, seeking: false, playbackRate: 1.25,
    readyState: 4, HAVE_FUTURE_DATA: 3, buffered,
  });
  watchNativeHlsStart(media as HTMLMediaElement, controller.signal);
  media.dispatchEvent(new Event("playing"));
  return { media, controller };
}

it("gives a buffered native start one same-frame seek only after playing failed to advance", () => {
  const { media, controller } = nativeStart();
  media.dispatchEvent(new Event("waiting"));
  vi.advanceTimersByTime(5000);
  media.dispatchEvent(new Event("playing"));
  vi.advanceTimersByTime(3999);
  expect(media.currentTime).toBe(0.000003);
  vi.advanceTimersByTime(1);
  expect(media.currentTime).toBe(0.001);
  media.currentTime = 0;
  media.dispatchEvent(new Event("playing"));
  vi.advanceTimersByTime(5000);
  expect(media.currentTime).toBe(0);
  controller.abort();
});

it("leaves ordinary playback, pause, empty buffers, seeks and replaced native sources alone", () => {
  for (const state of [
    { currentTime: 1 }, { paused: true }, { readyState: 2 }, { buffered: { length: 0 } },
    { seeking: true }, { src: "another.m3u8" }, { playbackRate: 0 }, { ended: true }, { error: { code: 2 } }, null,
  ]) {
    const { media, controller } = nativeStart();
    if (state) Object.assign(media, state);
    else controller.abort();
    const before = media.currentTime;
    vi.advanceTimersByTime(5000);
    expect(media.currentTime).toBe(before);
    controller.abort();
  }
});

function playback() {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  const open = vi.fn();
  let answer!: (code: number) => void;
  vi.stubGlobal("XMLHttpRequest", class {
    open = open;
    status = 0;
    onreadystatechange!: () => void;
    onloadend!: () => void;
    send() {
      answer = (code) => {
        this.status = code;
        this.onreadystatechange();
        this.onloadend();
      };
    }
    abort() { this.onloadend(); }
  });
  const range = (end: number): TimeRanges => ({ length: 1, start: () => 0, end: () => end });
  const media = Object.assign(new EventTarget(), {
    currentTime: 4, played: range(4), seeking: true, paused: false, buffered: range(15),
  }) as HTMLMediaElement;
  const resume = vi.fn(() => true);
  const fail = vi.fn();
  const controller = new AbortController();
  watchWorkerFile({
    media, url: "/film", durationMs: 180_000, signal: controller.signal,
    resume, fail, onOutage: vi.fn(), onMediaError: vi.fn(),
  });
  const seek = (at: number) => {
    media.currentTime = at;
    media.dispatchEvent(new Event("seeking"));
  };
  return { open, resume, fail, seek, controller, answer: (code: number) => answer(code) };
}

it("leaves buffered seeks alone and checks an unbuffered link once while seeking", async () => {
  const player = playback();
  player.seek(10);
  expect(player.open).not.toHaveBeenCalled();
  player.seek(40);
  player.seek(42);
  expect(player.open).toHaveBeenCalledExactlyOnceWith("HEAD", "/film");
  player.answer(401);
  await Promise.resolve();
  expect(player.resume).toHaveBeenCalledOnce();
  expect(player.fail).not.toHaveBeenCalled();
  player.controller.abort();
});

it("keeps a good link, respects denial and ignores a stale response after close", async () => {
  for (const status of [200, 403, 401]) {
    const player = playback();
    player.seek(40);
    if (status === 401) player.controller.abort();
    player.answer(status);
    await Promise.resolve();
    expect(player.resume).not.toHaveBeenCalled();
    expect(player.fail).toHaveBeenCalledTimes(status === 403 ? 1 : 0);
    player.controller.abort();
  }
});
