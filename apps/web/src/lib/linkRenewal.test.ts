import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PrismApiError } from "@prism/api-client";
import { keepLinkFresh, readerFetch } from "./linkRenewal";
import { prismClient } from "./store";

vi.mock("./store", () => ({ prismClient: { renewPlaybackSession: vi.fn() } }));

const renew = vi.mocked(prismClient.renewPlaybackSession);
const reopen = vi.fn(() => false);
const link = () => ({ session_id: "song", expires_at: new Date(Date.now() + 20_000).toISOString() });

describe("direct link lifetime", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("window", globalThis);
    vi.stubGlobal("document", Object.assign(new EventTarget(), { visibilityState: "visible" }));
    renew.mockReset();
    reopen.mockClear();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  function directPlayer() {
    const playback = new AbortController();
    const media = Object.assign(new EventTarget(), {
      autoplay: true, paused: true, ended: false, seeking: false, readyState: 0, currentTime: 0,
      HAVE_NOTHING: 0, HAVE_CURRENT_DATA: 2, HAVE_FUTURE_DATA: 3, webkitCurrentPlaybackTargetIsWireless: false,
    });
    const session = { ...link(), expires_at: new Date(Date.now() + 7_200_000).toISOString() };
    const apply = vi.fn(async () => { media.dispatchEvent(new Event("loadstart")); });
    const onFailed = vi.fn();
    renew.mockImplementation(async () => ({ ...session, stream_url: "fresh" }));
    keepLinkFresh({ session, media: media as unknown as HTMLMediaElement, signal: playback.signal, apply, onFailed, reopen });
    return { playback, media, apply, onFailed };
  }

  it("allows slow direct reads and one recovery per interruption", async () => {
    const { playback, media, apply, onFailed } = directPlayer();
    media.dispatchEvent(new Event("loadstart"));
    await vi.advanceTimersByTimeAsync(8000);
    media.dispatchEvent(new Event("progress"));
    await vi.advanceTimersByTimeAsync(8000);
    media.dispatchEvent(new Event("waiting"));
    expect(renew).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(2000);
    expect(apply).toHaveBeenCalledTimes(1);
    Object.assign(media, { readyState: 4, paused: false, currentTime: 1 });
    media.dispatchEvent(new Event("playing"));
    media.dispatchEvent(new Event("timeupdate"));
    await vi.advanceTimersByTimeAsync(20_000);
    expect(renew).toHaveBeenCalledTimes(1);
    Object.assign(media, { readyState: 1, seeking: true, currentTime: 68 });
    media.dispatchEvent(new Event("seeking"));
    await vi.advanceTimersByTimeAsync(10_000);
    expect(apply).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(renew).toHaveBeenCalledTimes(2);
    expect(onFailed).toHaveBeenCalledExactlyOnceWith("The renewed link couldn't load this file.");
    expect(vi.getTimerCount()).toBe(0);
    playback.abort();
  });

  it("doesn't reload paused, buffered, wireless or closed playback after silence", async () => {
    const { playback, media, onFailed } = directPlayer();
    for (const state of [
      { paused: true, readyState: 2 }, { paused: false, readyState: 4 },
      { paused: false, readyState: 1, webkitCurrentPlaybackTargetIsWireless: true },
    ]) {
      Object.assign(media, state);
      media.dispatchEvent(new Event("waiting"));
      await vi.advanceTimersByTimeAsync(11_000);
    }
    media.webkitCurrentPlaybackTargetIsWireless = false;
    media.dispatchEvent(new Event("waiting"));
    playback.abort();
    await vi.advanceTimersByTimeAsync(11_000);
    expect(renew).not.toHaveBeenCalled();
    expect(onFailed).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
  });

  it.each([401, 403, 404, 429, 503])("distinguishes denied range renewal from temporary HTTP %i errors", async (status) => {
    const onDenied = vi.fn();
    const session = { ...link(), stream_url: "song", media_file_id: "file", delivery: "s3_direct" as const };
    const read = readerFetch(session, onDenied);
    const refusal = new PrismApiError(status, "renew_failed", "Couldn't open this track");
    renew.mockRejectedValue(refusal);
    await vi.advanceTimersByTimeAsync(21_000);
    const results = await Promise.allSettled([read("song"), read("song")]);
    expect(results).toEqual(Array(2).fill({ status: "rejected", reason: refusal }));
    expect(renew).toHaveBeenCalledExactlyOnceWith("song");
    expect(onDenied).toHaveBeenCalledTimes(status === 429 || status >= 500 ? 0 : 1);
  });

  it("ignores a mid-request track change and removes both timer and wake listener", async () => {
    const playback = new AbortController();
    const apply = vi.fn();
    const onFailed = vi.fn();
    renew.mockImplementation(() => new Promise((resolve) => {
      setTimeout(() => resolve({ ...link(), stream_url: "new-song-link" }), 100);
    }));
    keepLinkFresh({ session: link(), signal: playback.signal, apply, onFailed, reopen });
    await vi.advanceTimersByTimeAsync(17_000);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(renew).toHaveBeenCalledExactlyOnceWith("song");
    playback.abort();
    await vi.advanceTimersByTimeAsync(100);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(renew).toHaveBeenCalledTimes(1);
    expect(apply).not.toHaveBeenCalled();
    expect(onFailed).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
  });

  it.each([400, 401, 403, 404])("stops on HTTP %i even after the tab wakes", async (status) => {
    const playback = new AbortController();
    const apply = vi.fn();
    const onFailed = vi.fn();
    renew.mockRejectedValue(new PrismApiError(status, "no_session", "Reopen this title"));
    keepLinkFresh({ session: link(), signal: playback.signal, apply, onFailed, reopen });
    await vi.advanceTimersByTimeAsync(17_100);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(renew).toHaveBeenCalledTimes(1);
    expect(apply).not.toHaveBeenCalled();
    expect(onFailed).toHaveBeenCalledExactlyOnceWith("Couldn't renew the stream link: Reopen this title");
    expect(vi.getTimerCount()).toBe(0);
  });

  it("reopens playback that a restarted worker no longer knows", async () => {
    const onFailed = vi.fn();
    renew.mockRejectedValue(new PrismApiError(404, "not_found", "start a new one"));
    reopen.mockReturnValueOnce(true);
    keepLinkFresh({ session: link(), signal: new AbortController().signal, apply: vi.fn(), onFailed, reopen });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(renew).toHaveBeenCalledTimes(1);
    expect(reopen).toHaveBeenCalledOnce();
    expect(onFailed).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("spaces retries across wake events and schedules the next fresh link after recovery", async () => {
    const playback = new AbortController();
    const apply = vi.fn();
    const onFailed = vi.fn();
    renew.mockRejectedValueOnce(new TypeError("offline"))
      .mockRejectedValueOnce(new PrismApiError(503, "unavailable", "Try again"))
      .mockImplementation(async () => ({ ...link(), stream_url: "new-song-link" }));
    keepLinkFresh({ session: link(), signal: playback.signal, apply, onFailed, reopen });
    await vi.advanceTimersByTimeAsync(17_999);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(renew).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(renew).toHaveBeenCalledTimes(2);
    expect(apply).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(apply).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(17_000);
    expect(apply).toHaveBeenCalledTimes(2);
    expect(onFailed).not.toHaveBeenCalled();
    playback.abort();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("stops after three delayed retries during an outage", async () => {
    const playback = new AbortController();
    const onFailed = vi.fn();
    renew.mockRejectedValue(new PrismApiError(503, "unavailable", "Try again"));
    keepLinkFresh({ session: link(), signal: playback.signal, apply: vi.fn(), onFailed, reopen });
    await vi.advanceTimersByTimeAsync(23_999);
    expect(renew).toHaveBeenCalledTimes(3);
    expect(onFailed).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(renew).toHaveBeenCalledTimes(4);
    expect(onFailed).toHaveBeenCalledExactlyOnceWith("Couldn't renew the stream link: Try again");
    expect(vi.getTimerCount()).toBe(0);
  });

  it("cancels the retry when playback closes during backoff", async () => {
    const playback = new AbortController();
    const onFailed = vi.fn();
    renew.mockRejectedValue(new PrismApiError(429, "busy", "Try later"));
    keepLinkFresh({ session: link(), signal: playback.signal, apply: vi.fn(), onFailed, reopen });
    await vi.advanceTimersByTimeAsync(17_500);
    playback.abort();
    expect(vi.getTimerCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(renew).toHaveBeenCalledTimes(1);
    expect(onFailed).not.toHaveBeenCalled();
  });

  it.each([false, true])("doesn't retry a rejected replacement source (closed: %s)", async (closed) => {
    const playback = new AbortController();
    const onFailed = vi.fn();
    renew.mockImplementation(async () => ({ ...link(), stream_url: "fresh" }));
    const apply = vi.fn(async () => {
      if (closed) playback.abort();
      throw new Error("Playback stopped");
    });
    keepLinkFresh({ session: link(), signal: playback.signal, apply, onFailed, reopen });
    await vi.advanceTimersByTimeAsync(60_000);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(renew).toHaveBeenCalledTimes(1);
    expect(apply).toHaveBeenCalledTimes(1);
    if (closed) expect(onFailed).not.toHaveBeenCalled();
    else expect(onFailed).toHaveBeenCalledExactlyOnceWith("Couldn't apply the renewed stream link: Playback stopped");
    expect(vi.getTimerCount()).toBe(0);
  });

  it("does not spin when a fresh link is already due by the device clock", async () => {
    const playback = new AbortController();
    const apply = vi.fn();
    renew.mockImplementation(async () => ({ ...link(), expires_at: new Date().toISOString(), stream_url: "fresh" }));
    keepLinkFresh({ session: link(), signal: playback.signal, apply, onFailed: vi.fn(), reopen });
    await vi.advanceTimersByTimeAsync(19_999);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(renew).toHaveBeenCalledTimes(1);
    expect(apply).toHaveBeenCalledTimes(1);
    playback.abort();
  });
});
