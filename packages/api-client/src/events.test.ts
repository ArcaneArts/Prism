import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PrismClient, SESSION_ENDED_CLOSE, tokenExpired } from "./client";

/** A WebSocket stand-in the test opens, feeds and closes by hand. */
class FakeSocket {
  static all: FakeSocket[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((msg: { data: string }) => void) | null = null;
  onclose: ((e: { code: number }) => void) | null = null;
  closed = false;
  constructor(public url: string) {
    FakeSocket.all.push(this);
  }
  get token(): string {
    return new URL(this.url).searchParams.get("token") ?? "";
  }
  open() {
    this.onopen?.();
  }
  message(event: unknown) {
    this.onmessage?.({ data: JSON.stringify(event) });
  }
  drop(code = 1006) {
    this.onclose?.({ code });
  }
  close() {
    this.closed = true;
  }
}

function jwt(expSecondsFromNow: number): string {
  const payload = btoa(JSON.stringify({ exp: Math.floor(Date.now() / 1000) + expSecondsFromNow }));
  return `h.${payload.replace(/=+$/, "")}.s`;
}

const last = () => FakeSocket.all[FakeSocket.all.length - 1]!;
const flush = () => vi.advanceTimersByTimeAsync(0);

describe("connectEvents", () => {
  beforeEach(() => {
    FakeSocket.all = [];
    vi.useFakeTimers();
    vi.spyOn(Math, "random").mockReturnValue(1); // no jitter: each wait is the full ceiling
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  function client(token: { value: string }, refresh = vi.fn(async () => null as string | null)) {
    const c = new PrismClient({
      baseUrl: "http://worker.test:8420",
      getAccessToken: () => token.value,
      onUnauthorized: refresh,
    });
    return { c, refresh };
  }

  it("delivers events and reconnects after a drop with the current token", async () => {
    const token = { value: jwt(3600) };
    const { c, refresh } = client(token);
    const events: unknown[] = [];
    const opens: boolean[] = [];
    c.connectEvents((e) => events.push(e), {
      webSocket: FakeSocket as unknown as typeof WebSocket,
      onOpen: (reconnected) => opens.push(reconnected),
    });
    await flush();
    expect(FakeSocket.all).toHaveLength(1);
    expect(last().url).toMatch(/^ws:\/\/worker\.test:8420\/api\/v1\/ws\?token=/);
    last().open();
    last().message({ type: "jobs_changed" });
    expect(events).toEqual([{ type: "jobs_changed" }]);

    token.value = jwt(7200);
    last().drop();
    await vi.advanceTimersByTimeAsync(999);
    expect(FakeSocket.all).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(FakeSocket.all).toHaveLength(2);
    expect(last().token).toBe(token.value);
    last().open();
    expect(opens).toEqual([false, true]);
    expect(refresh).not.toHaveBeenCalled();
  });

  it("backs off while the worker is unreachable, capped, and resets once connected", async () => {
    const token = { value: jwt(3600) };
    const { c } = client(token);
    c.connectEvents(() => {}, { webSocket: FakeSocket as unknown as typeof WebSocket, maxDelayMs: 8000 });
    await flush();
    const waits: number[] = [];
    for (let i = 0; i < 6; i++) {
      const before = FakeSocket.all.length;
      last().drop();
      let waited = 0;
      while (FakeSocket.all.length === before) {
        await vi.advanceTimersByTimeAsync(250);
        waited += 250;
      }
      waits.push(waited);
    }
    expect(waits).toEqual([1000, 2000, 4000, 8000, 8000, 8000]);
    last().open();
    last().drop();
    await vi.advanceTimersByTimeAsync(1000);
    expect(FakeSocket.all).toHaveLength(8);
  });

  it("gets a fresh token when the session closed the socket", async () => {
    const token = { value: jwt(3600) };
    const refresh = vi.fn(async () => {
      token.value = jwt(3600) + "fresh";
      return token.value;
    });
    const { c } = client(token, refresh);
    c.connectEvents(() => {}, { webSocket: FakeSocket as unknown as typeof WebSocket });
    await flush();
    last().open();
    last().drop(SESSION_ENDED_CLOSE);
    await vi.advanceTimersByTimeAsync(1000);
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(last().token).toBe(token.value);
    expect(last().token.endsWith("fresh")).toBe(true);
  });

  it("refreshes an expired token before connecting", async () => {
    const token = { value: jwt(-60) };
    const refresh = vi.fn(async () => {
      token.value = jwt(3600);
      return token.value;
    });
    const { c } = client(token, refresh);
    c.connectEvents(() => {}, { webSocket: FakeSocket as unknown as typeof WebSocket });
    await flush();
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(FakeSocket.all).toHaveLength(1);
    expect(tokenExpired(last().token)).toBe(false);
  });

  it("stops for good when disconnected", async () => {
    const token = { value: jwt(3600) };
    const { c } = client(token);
    const stop = c.connectEvents(() => {}, { webSocket: FakeSocket as unknown as typeof WebSocket });
    await flush();
    const first = last();
    first.open();
    stop();
    expect(first.closed).toBe(true);
    first.drop(1000);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(FakeSocket.all).toHaveLength(1);
  });

  it("drops queued events and stops reconnecting when the login changes", async () => {
    const token = { value: jwt(3600) };
    const { c: connection, refresh } = client(token);
    const receive = vi.fn();
    connection.connectEvents(receive, { webSocket: FakeSocket as unknown as typeof WebSocket });
    const first = last();
    first.open();
    connection.resetSession();
    token.value = jwt(7200);
    first.message({ type: "jobs_changed" });
    first.drop(SESSION_ENDED_CLOSE);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(first.closed).toBe(true);
    expect(receive).not.toHaveBeenCalled();
    expect(refresh).not.toHaveBeenCalled();
    expect(FakeSocket.all).toHaveLength(1);
  });
});

describe("tokenExpired", () => {
  it("reads exp and treats unreadable tokens as fresh", () => {
    expect(tokenExpired(jwt(3600))).toBe(false);
    expect(tokenExpired(jwt(5))).toBe(true);
    expect(tokenExpired(jwt(-1))).toBe(true);
    expect(tokenExpired("not-a-jwt")).toBe(false);
  });
});
