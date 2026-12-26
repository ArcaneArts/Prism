import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PrismApiError } from "@prism/api-client";
import { retryPolicy, waitToRetry } from "./reconnect";

const answer = (status: number, code = "http_error") => new PrismApiError(status, code, `HTTP ${status}`);

describe("which failures retry by themselves", () => {
  it.each([401, 408, 425, 429, 500, 502, 503, 504, 520, 524])("waits out HTTP %i", (status) => {
    expect(retryPolicy().delayAfter(answer(status))).toBe(1_000);
  });

  it.each([
    new TypeError("Failed to fetch"),
    new SyntaxError("Unexpected end of JSON input"),
    answer(403, "relay_auth_failed"),
  ])("waits out %s", (error) => {
    expect(retryPolicy().delayAfter(error)).toBe(1_000);
  });

  it.each([400, 403, 404, 409, 413, 501, 507])("asks the user about HTTP %i", (status) => {
    expect(retryPolicy().delayAfter(answer(status))).toBeNull();
  });

  it("asks the user about a missing receipt or an unreadable file", () => {
    expect(retryPolicy().delayAfter(new Error("Expose ETag"))).toBeNull();
    expect(retryPolicy().delayAfter(new DOMException("changed", "NotReadableError"))).toBeNull();
  });

  it("grows the delay to 30 seconds and never gives up on a lost connection", () => {
    const policy = retryPolicy();
    const delays = Array.from({ length: 500 }, () => policy.delayAfter(new TypeError("offline")));
    expect(delays.slice(0, 7)).toEqual([1_000, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000]);
    expect(new Set(delays.slice(5))).toEqual(new Set([30_000]));
    policy.restart();
    expect(policy.delayAfter(new TypeError("offline"))).toBe(1_000);
  });

  it("asks the user once a reachable worker has failed for minutes, not after a long outage", () => {
    const policy = retryPolicy();
    for (let i = 0; i < 100; i++) policy.delayAfter(new TypeError("offline"));
    const delays = Array.from({ length: 21 }, () => policy.delayAfter(answer(500)));
    expect(delays.slice(0, 20)).not.toContain(null);
    expect(delays[20]).toBeNull();
    expect(policy.delayAfter(answer(500))).toBe(1_000);
  });
});

describe("waiting for the connection", () => {
  let page: EventTarget & { visibilityState: string };

  beforeEach(() => {
    vi.useFakeTimers();
    page = Object.assign(new EventTarget(), { visibilityState: "hidden" });
    vi.stubGlobal("window", Object.assign(new EventTarget(), { setInterval, clearInterval }));
    vi.stubGlobal("document", page);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  function wait(delayMs: number, ...signals: AbortSignal[]) {
    const settled = vi.fn();
    void waitToRetry(delayMs, signals).then(settled);
    return settled;
  }

  it("lasts for the delay", async () => {
    const settled = wait(4_000);
    await vi.advanceTimersByTimeAsync(3_400);
    expect(settled).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1_000);
    expect(settled).toHaveBeenCalledExactlyOnceWith(false);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("ends at once when the browser is back online", async () => {
    const settled = wait(30_000);
    window.dispatchEvent(new Event("online"));
    await vi.advanceTimersByTimeAsync(0);
    expect(settled).toHaveBeenCalledExactlyOnceWith(true);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("ends when the page is shown, not when it is hidden", async () => {
    const settled = wait(30_000);
    page.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(0);
    expect(settled).not.toHaveBeenCalled();
    page.visibilityState = "visible";
    page.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(0);
    expect(settled).toHaveBeenCalledExactlyOnceWith(true);
  });

  it("ends right after a laptop wakes, although its timers stood still", async () => {
    const settled = wait(30_000);
    vi.setSystemTime(Date.now() + 3_600_000);
    await vi.advanceTimersByTimeAsync(500);
    expect(settled).toHaveBeenCalledExactlyOnceWith(false);
  });

  it("stops for the user and for a sign-out", async () => {
    for (const index of [0, 1]) {
      const signals = [new AbortController(), new AbortController()];
      const settled = wait(30_000, ...signals.map((controller) => controller.signal));
      signals[index]?.abort();
      await vi.advanceTimersByTimeAsync(0);
      expect(settled).toHaveBeenCalledTimes(1);
      expect(vi.getTimerCount()).toBe(0);
    }
  });
});
