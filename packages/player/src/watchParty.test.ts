import { describe, expect, it } from "vitest";
import {
  WatchPartySyncController,
  type SyncMedia,
  type WatchPartyClientMessage,
  type WatchPartyStateDto,
} from "./watchParty";

class FakeClock {
  t = 1_000_000;
  now() {
    return this.t;
  }
}

/** Deterministic media element: position advances with the fake clock while playing. */
class FakeMedia implements SyncMedia {
  pos = 0;
  rate = 1;
  isPaused = true;
  ready = true;
  stalled = false;
  clockHeld = false;
  seeks: number[] = [];
  playCalls = 0;
  rejectPlay = false;
  constructor(private clock: FakeClock, private lastT = clock.t) {}
  advance() {
    const dt = this.clock.t - this.lastT;
    this.lastT = this.clock.t;
    if (!this.isPaused && !this.stalled && !this.clockHeld) this.pos += dt * this.rate;
  }
  currentTimeMs() {
    this.advance();
    return this.pos;
  }
  paused() {
    return this.isPaused;
  }
  async play() {
    this.advance();
    this.playCalls += 1;
    if (this.rejectPlay) {
      const e = new Error("blocked");
      e.name = "NotAllowedError";
      throw e;
    }
    this.isPaused = false;
  }
  pause() {
    this.advance();
    this.isPaused = true;
  }
  seek(ms: number) {
    this.advance();
    this.pos = ms;
    this.seeks.push(ms);
  }
  setRate(rate: number) {
    this.advance();
    this.rate = rate;
  }
  canPlayThrough() {
    return this.ready;
  }
  isStalled() {
    return this.stalled && !this.isPaused;
  }
  durationMs() {
    return 3_600_000;
  }
}

const HOST = "00000000-0000-0000-0000-000000000001";
const ME = "00000000-0000-0000-0000-000000000002";

function state(partial: Partial<WatchPartyStateDto>): WatchPartyStateDto {
  return {
    status: "idle",
    position_ms: 0,
    anchor_server_time_ms: 0,
    playback_rate: 1,
    barrier_epoch: 0,
    resume_after_barrier: false,
    waiting_for: [],
    version: 1,
    control_mode: "host_only",
    host_user_id: HOST,
    ...partial,
  };
}

/** Server clock runs 5 s ahead of the local clock; one-way latency 40 ms. */
function setup(opts: { offset?: number; latency?: number } = {}) {
  const offset = opts.offset ?? 5_000;
  const latency = opts.latency ?? 40;
  const clock = new FakeClock();
  const media = new FakeMedia(clock);
  const sent: WatchPartyClientMessage[] = [];
  const ctl = new WatchPartySyncController({ send: (m) => sent.push(m), media, clock });
  const serverNow = () => clock.t + offset;
  // Answer the ping burst so the offset is known.
  const syncClock = () => {
    for (let i = 0; i < 6; i++) {
      ctl.tick();
      const ping = sent.filter((m) => m.type === "ping").at(-1) as { client_time_ms: number };
      clock.t += latency;
      const serverTime = serverNow();
      clock.t += latency;
      ctl.handleServerMessage({ type: "pong", client_time_ms: ping.client_time_ms, server_time_ms: serverTime });
      clock.t += 120;
    }
  };
  return { clock, media, sent, ctl, serverNow, syncClock, offset };
}

function welcome(ctl: WatchPartySyncController, st: WatchPartyStateDto) {
  ctl.handleServerMessage({
    type: "welcome",
    you: ME,
    server_time_ms: 0,
    recent_chat: [],
    room: {
      id: "room",
      invite_code: "ABC234",
      name: "Movie night",
      item_id: "item",
      item_title: "Movie",
      media_file_id: null,
      created_at: new Date(0).toISOString(),
      ws_path: "/api/v1/watch-party/room/ws",
      members: [],
      state: st,
    },
  });
}

describe("WatchPartySyncController", () => {
  it("keeps a failed access change visible until the room confirms new permissions", () => {
    const { ctl } = setup();
    const original = state({ host_user_id: ME });
    welcome(ctl, original);
    ctl.handleServerMessage({ type: "error", code: "storage_error", message: "Try again." });
    ctl.handleServerMessage({ type: "state", server_time_ms: 10, state: { ...original, version: 2, status: "paused" } });
    expect(ctl.snapshot().error?.code).toBe("storage_error");
    ctl.setControlMode("open");
    ctl.handleServerMessage({ type: "state", server_time_ms: 20, state: { ...original, version: 3, control_mode: "open" } });
    expect(ctl.snapshot().error).toBeNull();
  });

  it("updates who is buffering without replaying the same barrier", () => {
    const { ctl, media, sent } = setup();
    const barrier = state({ status: "buffering", position_ms: 8000, barrier_epoch: 1, waiting_for: [HOST, ME] });
    welcome(ctl, barrier);
    ctl.handleServerMessage({ type: "state", server_time_ms: 10, state: { ...barrier, waiting_for: [HOST] } });
    expect(ctl.snapshot().state?.waiting_for).toEqual([HOST]);
    expect(media.seeks).toEqual([8000]);
    expect(sent.filter(message => message.type === "buffer_state")).toHaveLength(1);
  });

  it("drops room details and local control when access ends", () => {
    const { ctl, media, sent, syncClock, serverNow } = setup();
    syncClock();
    welcome(ctl, state({ status: "playing", anchor_server_time_ms: serverNow(), host_user_id: ME }));
    expect(media.paused()).toBe(false);
    media.setRate(1.5);
    ctl.handleServerMessage({ type: "closed", reason: "Access ended" });
    const count = sent.length;
    ctl.requestPlay();
    ctl.sendChat("stale");
    welcome(ctl, state({ version: 5, control_mode: "open" }));
    expect(media.paused()).toBe(true);
    expect(media.rate).toBe(1);
    expect(ctl.snapshot()).toMatchObject({
      room: null, state: null, you: null, closed: "Access ended", members: [], chat: [],
      isHost: false, canControl: false,
    });
    expect(sent).toHaveLength(count);
  });

  it("restores a paused welcome after the source loads and resets the clock", () => {
    const { ctl, media } = setup();
    media.ready = false;
    welcome(ctl, state({ status: "paused", position_ms: 12_000 }));
    media.pos = 0;
    ctl.tick();
    expect(media.pos).toBe(0);
    media.ready = true;
    ctl.tick();
    expect(media.paused()).toBe(true);
    expect(media.pos).toBe(12_000);
    const count = media.seeks.length;
    ctl.tick();
    expect(media.seeks).toHaveLength(count);
  });

  it("estimates the server clock offset from the best ping sample", () => {
    const { ctl, syncClock, offset } = setup({ offset: 5_000, latency: 40 });
    syncClock();
    expect(Math.abs((ctl.clockOffsetMs() ?? 0) - offset)).toBeLessThanOrEqual(1);
    expect(ctl.snapshot().rttMs).toBe(80);
  });

  it("follows a barrier: pause, seek to the barrier position, then ack ready once buffered", () => {
    const { ctl, media, sent, syncClock } = setup();
    syncClock();
    media.ready = false;
    welcome(ctl, state({ status: "buffering", position_ms: 42_000, barrier_epoch: 3, version: 5, resume_after_barrier: true }));
    expect(media.isPaused).toBe(true);
    expect(media.seeks).toContain(42_000);
    ctl.tick();
    expect(sent.some((m) => m.type === "buffer_state")).toBe(false);
    media.ready = true;
    ctl.tick();
    const ack = sent.filter((m) => m.type === "buffer_state");
    expect(ack).toEqual([{ type: "buffer_state", epoch: 3, ready: true, position_ms: 42_000 }]);
    ctl.tick();
    expect(sent.filter((m) => m.type === "buffer_state")).toHaveLength(1);
  });

  it("starts exactly at the shared anchor instant and reports positions with server timestamps", async () => {
    const { ctl, media, sent, clock, serverNow, syncClock } = setup();
    syncClock();
    welcome(ctl, state({ status: "buffering", position_ms: 10_000, barrier_epoch: 1, version: 2 }));
    ctl.tick();
    const anchor = serverNow() + 400;
    ctl.handleServerMessage({ type: "state", server_time_ms: serverNow(), state: state({ status: "playing", position_ms: 10_000, anchor_server_time_ms: anchor, barrier_epoch: 1, version: 3 }) });
    clock.t += 300;
    ctl.tick();
    expect(media.isPaused).toBe(true);
    clock.t += 100;
    ctl.tick();
    await Promise.resolve();
    expect(media.isPaused).toBe(false);
    expect(media.playCalls).toBe(1);
    clock.t += 1_000;
    ctl.tick();
    const report = sent.filter((m) => m.type === "report").at(-1) as Extract<WatchPartyClientMessage, { type: "report" }>;
    expect(report.playing).toBe(true);
    expect(Math.abs(report.position_ms - 11_000)).toBeLessThanOrEqual(2);
    expect(Math.abs(report.sampled_server_time_ms - serverNow())).toBeLessThanOrEqual(1);
    expect(Math.abs(ctl.expectedPositionMs() - 11_000)).toBeLessThanOrEqual(2);
  });

  it("applies rate nudges and re-derives hard seeks from the authoritative projection", async () => {
    const { ctl, media, clock, serverNow, syncClock } = setup();
    syncClock();
    welcome(ctl, state({ status: "playing", position_ms: 0, anchor_server_time_ms: serverNow() - 60_000, barrier_epoch: 1, version: 4 }));
    await Promise.resolve();
    expect(Math.abs(media.pos - 60_000)).toBeLessThanOrEqual(1);
    ctl.handleServerMessage({ type: "correction", drift_ms: 200, playback_rate: 0.95, hard_seek_to_ms: null });
    expect(media.rate).toBe(0.95);
    expect(ctl.snapshot().lastDriftMs).toBe(200);
    clock.t += 2_000;
    media.pos += 9_000; // local glitch
    ctl.handleServerMessage({ type: "correction", drift_ms: 9_000, playback_rate: 1, hard_seek_to_ms: 0 });
    expect(media.rate).toBe(1);
    expect(Math.abs(media.currentTimeMs() - ctl.expectedPositionMs())).toBeLessThanOrEqual(1);
  });

  it("reports a persistent stall so the room re-barriers", async () => {
    const { ctl, media, sent, clock, serverNow, syncClock } = setup();
    syncClock();
    welcome(ctl, state({ status: "playing", position_ms: 0, anchor_server_time_ms: serverNow() - 1_000, barrier_epoch: 2, version: 4 }));
    await Promise.resolve();
    media.stalled = true;
    ctl.tick();
    clock.t += 600;
    ctl.tick();
    expect(sent.some((m) => m.type === "buffer_state" && !m.ready)).toBe(false);
    clock.t += 700;
    ctl.tick();
    clock.t += 700;
    ctl.tick();
    expect(sent.filter((m) => m.type === "buffer_state" && !m.ready)).toHaveLength(1);
  });

  it("pauses and holds the authoritative frame; ignores stale versions", async () => {
    const { ctl, media, serverNow, syncClock } = setup();
    syncClock();
    welcome(ctl, state({ status: "playing", position_ms: 0, anchor_server_time_ms: serverNow() - 5_000, barrier_epoch: 1, version: 4 }));
    await Promise.resolve();
    ctl.handleServerMessage({ type: "state", server_time_ms: 0, state: state({ status: "paused", position_ms: 5_123, barrier_epoch: 1, version: 5 }) });
    expect(media.isPaused).toBe(true);
    expect(media.pos).toBe(5_123);
    ctl.handleServerMessage({ type: "state", server_time_ms: 0, state: state({ status: "playing", position_ms: 0, anchor_server_time_ms: 0, barrier_epoch: 1, version: 4 }) });
    expect(ctl.snapshot().state?.status).toBe("paused");
  });

  it("surfaces autoplay blocking and resumes after a gesture", async () => {
    const { ctl, media, serverNow, syncClock } = setup();
    syncClock();
    media.rejectPlay = true;
    welcome(ctl, state({ status: "playing", position_ms: 0, anchor_server_time_ms: serverNow() - 1_000, barrier_epoch: 1, version: 2 }));
    await new Promise((r) => setTimeout(r, 0));
    expect(ctl.snapshot().autoplayBlocked).toBe(true);
    media.rejectPlay = false;
    ctl.resumeAfterGesture();
    await Promise.resolve();
    expect(media.isPaused).toBe(false);
  });

  it("exposes host / open-control permissions and command messages", () => {
    const { ctl, sent } = setup();
    welcome(ctl, state({ status: "idle", host_user_id: HOST, control_mode: "host_only" }));
    expect(ctl.snapshot().canControl).toBe(false);
    ctl.handleServerMessage({ type: "state", server_time_ms: 0, state: state({ host_user_id: HOST, control_mode: "open", version: 2 }) });
    expect(ctl.snapshot().canControl).toBe(true);
    ctl.requestSeek(-50);
    ctl.sendChat("  hi  ");
    ctl.sendChat("   ");
    expect(sent.filter((m) => m.type !== "ping")).toEqual([
      { type: "seek", position_ms: 0 },
      { type: "chat", text: "hi" },
    ]);
  });

  it("checks current permissions on every transport request, including after host transfer", () => {
    const { ctl, sent } = setup();
    const transport = () => {
      ctl.requestPlay();
      ctl.requestSeek(12_500);
      ctl.requestPause();
    };
    transport();
    welcome(ctl, state({ host_user_id: ME }));
    transport();
    ctl.handleServerMessage({ type: "state", server_time_ms: 0, state: state({ version: 2, host_user_id: HOST }) });
    transport();
    ctl.handleServerMessage({ type: "state", server_time_ms: 0, state: state({ version: 3, control_mode: "open" }) });
    transport();
    ctl.handleServerMessage({ type: "state", server_time_ms: 0, state: state({ version: 4, control_mode: "host_only" }) });
    transport();
    const allowed = [{ type: "play" }, { type: "seek", position_ms: 12_500 }, { type: "pause", position_ms: 0 }];
    expect(sent.filter(message => message.type !== "ping")).toEqual([...allowed, ...allowed]);
  });

  it("retries a barrier seek that was lost before the media loaded", () => {
    const { ctl, media, sent, syncClock } = setup();
    syncClock();
    media.ready = false;
    welcome(ctl, state({ status: "buffering", position_ms: 30_000, barrier_epoch: 1, version: 2 }));
    media.pos = 0; // the element reset its position when the source attached
    media.ready = true;
    ctl.tick();
    expect(sent.some((m) => m.type === "buffer_state")).toBe(false);
    expect(media.pos).toBe(30_000);
    ctl.tick();
    expect(sent.filter((m) => m.type === "buffer_state")).toEqual([
      { type: "buffer_state", epoch: 1, ready: true, position_ms: 30_000 },
    ]);
  });

  it("catches up after a stall too short to re-barrier the room", async () => {
    const { ctl, media, sent, clock, serverNow, syncClock } = setup();
    syncClock();
    welcome(ctl, state({ status: "playing", position_ms: 0, anchor_server_time_ms: serverNow() - 1_000, barrier_epoch: 2, version: 4 }));
    ctl.tick();
    await Promise.resolve();
    ctl.tick();
    media.stalled = true;
    ctl.tick();
    clock.t += 900;
    ctl.tick();
    media.stalled = false;
    expect(ctl.expectedPositionMs() - media.currentTimeMs()).toBeGreaterThan(800);
    ctl.tick();
    expect(Math.abs(media.currentTimeMs() - ctl.expectedPositionMs())).toBeLessThanOrEqual(2);
    expect(sent.some((m) => m.type === "buffer_state" && !m.ready)).toBe(false);
  });

  it("re-aligns once when play() resolves late", async () => {
    const { ctl, media, clock, serverNow, syncClock } = setup();
    syncClock();
    welcome(ctl, state({ status: "buffering", position_ms: 10_000, barrier_epoch: 1, version: 2 }));
    ctl.tick();
    const anchor = serverNow() + 400;
    ctl.handleServerMessage({ type: "state", server_time_ms: serverNow(), state: state({ status: "playing", position_ms: 10_000, anchor_server_time_ms: anchor, barrier_epoch: 1, version: 3 }) });
    // play() takes 350 ms to actually start the media.
    let release!: () => void;
    media.play = () =>
      new Promise<void>((resolve) => {
        media.playCalls += 1;
        release = () => {
          media.advance();
          media.isPaused = false;
          resolve();
        };
      });
    clock.t += 400;
    ctl.tick();
    expect(media.playCalls).toBe(1);
    clock.t += 350;
    release();
    await Promise.resolve();
    expect(Math.abs(media.currentTimeMs() - ctl.expectedPositionMs())).toBeGreaterThan(300);
    ctl.tick();
    expect(Math.abs(media.currentTimeMs() - ctl.expectedPositionMs())).toBeLessThanOrEqual(2);
    // Only once: small later differences are left to the server's rate nudges.
    const seeks = media.seeks.length;
    media.pos -= 60;
    clock.t += 100;
    ctl.tick();
    expect(media.seeks.length).toBe(seeks);
  });

  it.each([0, 2_000])("recovers when ready media stops advancing at %i ms", async (freezeAt) => {
    const { ctl, media, sent, clock, serverNow, syncClock } = setup();
    syncClock();
    welcome(ctl, state({ status: "playing", anchor_server_time_ms: serverNow(), barrier_epoch: 1 }));
    await Promise.resolve();
    clock.t += freezeAt;
    ctl.tick();
    media.clockHeld = true;
    for (let elapsed = 0; elapsed < 900; elapsed += 50) {
      clock.t += 50;
      ctl.tick();
    }
    expect(media.paused()).toBe(false);
    expect(media.canPlayThrough()).toBe(true);
    expect(media.isStalled()).toBe(false);
    expect(media.currentTimeMs()).toBe(freezeAt);
    expect(media.seeks).toEqual([]);
    media.clockHeld = false;
    clock.t += 50;
    ctl.tick();
    expect(media.currentTimeMs()).toBe(ctl.expectedPositionMs());
    clock.t += 500;
    ctl.tick();
    expect(media.seeks).toEqual([freezeAt + 950]);
    expect(sent.some((message) => message.type === "buffer_state" && !message.ready)).toBe(false);
  });

  it("does not start another catch-up seek while the previous one settles", () => {
    const { ctl, media, clock, serverNow, syncClock } = setup();
    syncClock();
    welcome(ctl, state({ status: "playing", anchor_server_time_ms: serverNow(), barrier_epoch: 1 }));
    const seek = media.seek.bind(media);
    media.seek = (targetMs) => {
      seek(targetMs);
      media.stalled = true;
    };
    const waitForData = (delayMs: number) => {
      ctl.tick();
      clock.t += delayMs;
      ctl.tick();
      media.stalled = false;
      ctl.tick();
    };
    media.stalled = true;
    waitForData(800);
    expect(media.seeks).toEqual([800]);
    waitForData(250);
    clock.t += 50;
    ctl.tick();
    expect(media.seeks).toEqual([800]);
    expect(media.currentTimeMs()).toBe(850);
    media.stalled = true;
    waitForData(500);
    expect(media.seeks).toEqual([800, 1600]);
  });

  it("requests one barrier when ready media never starts advancing", async () => {
    const { ctl, media, sent, clock, serverNow, syncClock } = setup();
    syncClock();
    media.clockHeld = true;
    welcome(ctl, state({ status: "playing", anchor_server_time_ms: serverNow(), barrier_epoch: 1 }));
    await Promise.resolve();
    clock.t += 1_199;
    ctl.tick();
    expect(sent.some((message) => message.type === "buffer_state")).toBe(false);
    clock.t += 1;
    ctl.tick();
    clock.t += 500;
    ctl.tick();
    expect(sent.filter((message) => message.type === "buffer_state")).toEqual([
      { type: "buffer_state", epoch: 1, ready: false, position_ms: 0 },
    ]);
    expect(media.seeks).toEqual([]);
  });

  it("does not let an old play promise block a new barrier or report a stale rejection", async () => {
    const { ctl, media, clock, serverNow, syncClock } = setup();
    syncClock();
    const play = media.play.bind(media);
    let rejectOld!: (error: Error) => void;
    media.play = () => new Promise<void>((_, reject) => {
      media.isPaused = false;
      rejectOld = reject;
    });
    welcome(ctl, state({ status: "playing", anchor_server_time_ms: serverNow(), barrier_epoch: 1 }));
    media.play = play;
    const seek = { position_ms: 12_000, barrier_epoch: 2 };
    ctl.handleServerMessage({ type: "state", server_time_ms: serverNow(), state: state({ ...seek, status: "buffering", version: 2 }) });
    ctl.handleServerMessage({ type: "state", server_time_ms: serverNow(), state: state({ ...seek, status: "playing", anchor_server_time_ms: serverNow(), version: 3 }) });
    rejectOld(new DOMException("blocked", "NotAllowedError"));
    await Promise.resolve();
    clock.t += 500;
    ctl.tick();
    expect(ctl.snapshot().autoplayBlocked).toBe(false);
    expect(media.paused()).toBe(false);
    expect(media.currentTimeMs()).toBe(12_500);
  });

  it("refreshes the clock offset when clearing a barrier after high-RTT congestion", () => {
    const { ctl, sent, clock, serverNow, offset } = setup();
    // Simulate 6 congested asymmetric pings on join (1000ms up, 2200ms down -> skewed offset).
    for (let i = 0; i < 6; i++) {
      ctl.tick();
      const ping = sent.filter((m) => m.type === "ping").at(-1) as { client_time_ms: number };
      clock.t += 1000;
      const serverTime = serverNow();
      clock.t += 2200;
      ctl.handleServerMessage({ type: "pong", client_time_ms: ping.client_time_ms, server_time_ms: serverTime });
    }
    expect(Math.abs((ctl.clockOffsetMs() ?? 0) - offset)).toBeGreaterThan(500);
    // Network recovers as the barrier completes; controller must re-ping immediately.
    const pingsBefore = sent.filter((m) => m.type === "ping").length;
    welcome(ctl, state({ status: "buffering", position_ms: 0, barrier_epoch: 1, version: 2 }));
    const pingsAfter = sent.filter((m) => m.type === "ping");
    expect(pingsAfter.length).toBeGreaterThan(pingsBefore);
    const freshPing = pingsAfter.at(-1) as { client_time_ms: number };
    clock.t += 5;
    const serverTime = serverNow();
    clock.t += 5;
    ctl.handleServerMessage({ type: "pong", client_time_ms: freshPing.client_time_ms, server_time_ms: serverTime });
    expect(ctl.clockOffsetMs()).toBe(offset);
  });

  it("a late joiner waits for data, then starts at the live position", async () => {
    const { ctl, media, clock, serverNow, syncClock } = setup();
    syncClock();
    media.ready = false;
    welcome(ctl, state({ status: "playing", position_ms: 0, anchor_server_time_ms: serverNow() - 20_000, barrier_epoch: 1, version: 3 }));
    ctl.tick();
    expect(media.playCalls).toBe(0);
    clock.t += 500;
    media.ready = true;
    ctl.tick();
    await Promise.resolve();
    expect(media.playCalls).toBe(1);
    expect(Math.abs(media.currentTimeMs() - 20_500)).toBeLessThanOrEqual(2);
  });
});
