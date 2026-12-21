import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { keepLinkFresh } from "./linkRenewal";
import { prismClient } from "./store";

vi.mock("./store", () => ({ prismClient: { renewPlaybackSession: vi.fn() } }));

const renew = vi.mocked(prismClient.renewPlaybackSession);
const link = () => ({ session_id: "song", expires_at: new Date(Date.now() + 20_000).toISOString() });

describe("direct link lifetime", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("window", globalThis);
    vi.stubGlobal("document", Object.assign(new EventTarget(), { visibilityState: "visible" }));
    renew.mockReset();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("ignores a mid-request track change and removes both timer and wake listener", async () => {
    const playback = new AbortController();
    const apply = vi.fn();
    const onFailed = vi.fn();
    renew.mockImplementation(() => new Promise((resolve) => {
      setTimeout(() => resolve({ ...link(), stream_url: "new-song-link" }), 100);
    }));
    keepLinkFresh({ session: link(), signal: playback.signal, apply, onFailed });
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
});
