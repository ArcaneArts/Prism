import { describe, expect, it } from "vitest";
import type { ProgressDto, UpdateProgressRequest } from "@prism/api-client";
import { ProgressQueue, isRetryableProgressError, memoryProgressStorage } from "./progressQueue";

const req = (position_ms: number): UpdateProgressRequest => ({
  position_ms,
  percent_complete: 0.5,
  playback_rate: 1,
  completed: false,
  selected_audio_stream: null,
  selected_subtitle_stream: null,
});

const dto = (position_ms: number, stale = false): ProgressDto => ({
  position_ms,
  percent_complete: 0.5,
  playback_rate: 1,
  completed: false,
  play_count: 0,
  selected_audio_stream: null,
  selected_subtitle_stream: null,
  last_played_at: null,
  stale,
});

class Offline extends Error {}
const httpError = (status: number) => Object.assign(new Error(`status ${status}`), { status });

/** A worker that can be taken offline, recording what reaches it. */
function worker() {
  const received: Array<{ itemId: string; req: UpdateProgressRequest }> = [];
  const state = { online: true, fail: null as null | (() => unknown), staleFor: new Set<string>() };
  const send = async (itemId: string, r: UpdateProgressRequest) => {
    if (!state.online) throw new Offline("Failed to fetch");
    if (state.fail) throw state.fail();
    received.push({ itemId, req: r });
    return dto(state.staleFor.has(itemId) ? 99_000 : r.position_ms, state.staleFor.has(itemId));
  };
  return { received, state, send };
}

function clock(start = Date.parse("2026-12-16T10:00:00Z")) {
  let t = start;
  return { now: () => new Date(t), tick: (ms: number) => (t += ms) };
}

describe("ProgressQueue", () => {
  it("sends straight away while online, stamped with this device's time", async () => {
    const w = worker();
    const c = clock();
    const q = new ProgressQueue(memoryProgressStorage(), w.send, c.now);
    expect((await q.write("me", "a", req(1000)))?.position_ms).toBe(1000);
    expect(w.received[0]?.req.client_updated_at).toBe("2026-12-16T10:00:00.000Z");
    expect(q.pending()).toEqual([]);
  });

  it("keeps offline writes with their device time and replays them oldest first", async () => {
    const w = worker();
    const c = clock();
    const storage = memoryProgressStorage();
    const q = new ProgressQueue(storage, w.send, c.now);
    w.state.online = false;
    expect(await q.write("me", "book", req(1000))).toBeNull();
    c.tick(5000);
    await q.write("me", "song", req(200));
    c.tick(5000);
    await q.write("me", "book", req(3000)); // replaces the older write for the same item
    expect(q.pending("me").map((p) => [p.itemId, p.req.position_ms])).toEqual([
      ["song", 200],
      ["book", 3000],
    ]);

    // Still there after a restart (a new queue over the same storage).
    const again = new ProgressQueue(storage, w.send, c.now);
    c.tick(60_000);
    w.state.online = true;
    const result = await again.flush("me");
    expect(result).toMatchObject({ sent: 2, dropped: 0, kept: 0 });
    expect(w.received.map((r) => [r.itemId, r.req.position_ms, r.req.client_updated_at])).toEqual([
      ["song", 200, "2026-12-16T10:00:05.000Z"],
      ["book", 3000, "2026-12-16T10:00:10.000Z"],
    ]);
    expect(again.pending()).toEqual([]);
  });

  it("stops while the worker is unreachable and keeps the rest", async () => {
    const w = worker();
    const c = clock();
    const q = new ProgressQueue(memoryProgressStorage(), w.send, c.now);
    w.state.online = false;
    await q.write("me", "a", req(1));
    c.tick(1);
    await q.write("me", "b", req(2));
    w.state.fail = () => httpError(503);
    w.state.online = true;
    expect(await q.flush("me")).toMatchObject({ sent: 0, kept: 2 });
    w.state.fail = null;
    expect(await q.flush("me")).toMatchObject({ sent: 2, kept: 0 });
  });

  it("drops writes the worker refuses for good", async () => {
    const w = worker();
    const q = new ProgressQueue(memoryProgressStorage(), w.send);
    w.state.online = false;
    await q.write("me", "gone", req(1));
    w.state.online = true;
    w.state.fail = () => httpError(404);
    expect(await q.flush("me")).toMatchObject({ sent: 0, dropped: 1, kept: 0 });
    expect(q.pending()).toEqual([]);
    await expect(q.write("me", "gone", req(2))).rejects.toThrow("404");
    expect(q.pending()).toEqual([]);
  });

  it("reports writes the worker answered with a newer position", async () => {
    const w = worker();
    const q = new ProgressQueue(memoryProgressStorage(), w.send);
    w.state.online = false;
    await q.write("me", "a", req(1000));
    w.state.online = true;
    w.state.staleFor.add("a");
    const result = await q.flush("me");
    expect(result.stale).toEqual([{ itemId: "a", progress: dto(99_000, true) }]);
  });

  it("replays only the owner's writes, so a profile switch can't misfile them", async () => {
    const w = worker();
    const c = clock();
    const q = new ProgressQueue(memoryProgressStorage(), w.send, c.now);
    w.state.online = false;
    await q.write("server|ana|main", "a", req(1));
    await q.write("server|ana|kids", "b", req(2));
    w.state.online = true;
    await q.flush("server|ana|kids");
    expect(w.received.map((r) => r.itemId)).toEqual(["b"]);
    expect(q.pending().map((p) => p.owner)).toEqual(["server|ana|main"]);
  });

  it("forgets a queued write once a newer one for the item gets through", async () => {
    const w = worker();
    const c = clock();
    const q = new ProgressQueue(memoryProgressStorage(), w.send, c.now);
    w.state.online = false;
    await q.write("me", "a", req(1));
    w.state.online = true;
    c.tick(1000);
    await q.write("me", "a", req(2));
    expect(q.pending()).toEqual([]);
  });

  it("runs one flush at a time", async () => {
    const w = worker();
    const q = new ProgressQueue(memoryProgressStorage(), w.send);
    w.state.online = false;
    await q.write("me", "a", req(1));
    w.state.online = true;
    const [one, two] = await Promise.all([q.flush("me"), q.flush("me")]);
    expect(one).toBe(two);
    expect(w.received).toHaveLength(1);
  });

  it("treats no answer, 401, 408, 429 and 5xx as worth retrying", () => {
    expect(isRetryableProgressError(new TypeError("Failed to fetch"))).toBe(true);
    for (const s of [401, 408, 429, 500, 503]) expect(isRetryableProgressError(httpError(s))).toBe(true);
    for (const s of [400, 403, 404, 422]) expect(isRetryableProgressError(httpError(s))).toBe(false);
  });
});
