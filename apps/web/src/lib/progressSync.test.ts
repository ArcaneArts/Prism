import { beforeEach, describe, expect, it, vi } from "vitest";
import { QueryClient } from "@tanstack/react-query";
import type { UpdateProgressRequest } from "@prism/api-client";

const session = vi.hoisted(() => ({
  state: { serverUrl: "https://prism.test", user: { id: "ana" } as { id: string } | null },
  online: true,
  sent: [] as Array<{ itemId: string; req: UpdateProgressRequest }>,
  staleAt: null as number | null,
  controller: new AbortController(),
  hold: null as Promise<void> | null,
}));

vi.mock("./store", () => ({
  useAuthStore: { getState: () => session.state },
  prismClient: {
    get profileSignal() { return session.controller.signal; },
    updateProgress: async (itemId: string, req: UpdateProgressRequest) => {
      if (!session.online) throw new TypeError("Failed to fetch");
      session.sent.push({ itemId, req });
      const stale = session.staleAt !== null;
      if (session.hold) await session.hold;
      return {
        position_ms: stale ? session.staleAt : req.position_ms,
        percent_complete: 0.5,
        playback_rate: 1,
        completed: false,
        play_count: 0,
        selected_audio_stream: null,
        selected_subtitle_stream: null,
        last_played_at: null,
        stale,
      };
    },
  },
}));

import { progressOwner, rememberProgressProfile, replayProgress, saveProgress } from "./progressSync";

const req = (position_ms: number): UpdateProgressRequest => ({
  position_ms,
  percent_complete: 0.5,
  playback_rate: 1,
  completed: false,
  selected_audio_stream: null,
  selected_subtitle_stream: null,
});

const settle = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  const data = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v),
    removeItem: (k: string) => void data.delete(k),
  });
  session.state = { serverUrl: "https://prism.test", user: { id: "ana" } };
  session.online = true;
  session.sent = [];
  session.staleAt = null;
  session.controller = new AbortController();
  session.hold = null;
});

describe("progressSync", () => {
  it("files writes under the server, user and remembered profile", () => {
    expect(progressOwner()).toBe("https://prism.test|ana|main");
    rememberProgressProfile("kids");
    expect(progressOwner()).toBe("https://prism.test|ana|kids");
    // Another account on this browser doesn't inherit it.
    session.state = { serverUrl: "https://prism.test", user: { id: "bo" } };
    expect(progressOwner()).toBe("https://prism.test|bo|main");
    session.state = { serverUrl: "https://prism.test", user: null };
    expect(progressOwner()).toBeNull();
  });

  it("queues offline writes with their device time and replays them for the same profile", async () => {
    rememberProgressProfile("kids");
    session.online = false;
    saveProgress("book", req(1000));
    await settle();
    expect(session.sent).toEqual([]);

    // Switching profile while offline: the kids profile's write stays queued under it.
    rememberProgressProfile(null);
    session.online = true;
    const qc = new QueryClient();
    expect(await replayProgress(qc)).toBeNull();
    expect(session.sent).toEqual([]);

    rememberProgressProfile("kids");
    const result = await replayProgress(qc);
    expect(result).toMatchObject({ sent: 1, kept: 0 });
    expect(session.sent[0]?.itemId).toBe("book");
    expect(session.sent[0]?.req.client_updated_at).toMatch(/^\d{4}-\d\d-\d\dT/);
  });

  it("shows the worker's newer position when a replayed write was stale", async () => {
    rememberProgressProfile(null);
    session.online = false;
    saveProgress("song", req(1000));
    await settle();
    const qc = new QueryClient();
    qc.setQueryData(["listen-home"], { continue_listening: [{ id: "song", item_kind: "track", client_tab: "listen", progress: null }] });
    session.online = true;
    session.staleAt = 50_000;
    const result = await replayProgress(qc);
    expect(result?.stale).toHaveLength(1);
    const home = qc.getQueryData<{ continue_listening: Array<{ progress: { position_ms: number } }> }>(["listen-home"]);
    expect(home?.continue_listening[0]?.progress.position_ms).toBe(50_000);
  });

  it("keeps the confirmed profile when another tab changes its saved profile", async () => {
    rememberProgressProfile("kids");
    localStorage.removeItem("prism_progress_profile_v1");
    saveProgress("book", req(1000));
    await settle();
    expect(progressOwner()).toBe("https://prism.test|ana|kids");
    expect(session.sent[0]?.req).toMatchObject({ expected_profile_key: "kids" });
  });

  it("waits for this session's profile before replaying an offline launch", async () => {
    rememberProgressProfile("kids");
    session.online = false;
    saveProgress("book", req(1000));
    await settle();
    session.controller.abort();
    session.controller = new AbortController();
    session.online = true;
    const cache = new QueryClient();
    expect(progressOwner()).toBe("https://prism.test|ana|kids");
    expect(await replayProgress(cache)).toBeNull();
    rememberProgressProfile(null);
    expect(await replayProgress(cache)).toBeNull();
    expect(session.sent).toEqual([]);
    rememberProgressProfile("kids");
    expect(await replayProgress(cache)).toMatchObject({ sent: 1 });
  });

  it.each(["write", "replay"])("ignores a stale %s response after a new login to the same profile", async (operation) => {
    rememberProgressProfile(null);
    const cache = new QueryClient();
    if (operation === "replay") {
      session.online = false;
      saveProgress("book", req(1000));
      await settle();
      session.online = true;
    }
    let release = () => {};
    session.hold = new Promise<void>((resolve) => { release = resolve; });
    session.staleAt = 50_000;
    const pending = operation === "replay" ? replayProgress(cache) : saveProgress("book", req(1000), cache);
    expect(session.sent).toHaveLength(1);
    session.controller.abort();
    session.controller = new AbortController();
    rememberProgressProfile(null);
    const home = { continue_listening: [{ id: "book", item_kind: "audiobook", client_tab: "listen", progress: null }] };
    cache.setQueryData(["listen-home"], home);
    release();
    await pending;
    await settle();
    expect(cache.getQueryData(["listen-home"])).toEqual(home);
    expect(cache.getQueryState(["listen-home"])?.isInvalidated).toBe(false);
  });
});
