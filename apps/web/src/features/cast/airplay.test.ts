import { describe, expect, it, vi } from "vitest";
import { AirPlayLink, isLocalOnlyUrl, playbackPoint, swapSource, type SwappableMedia } from "./airplay";

describe("isLocalOnlyUrl", () => {
  it("flags blob: and loopback sources", () => {
    expect(isLocalOnlyUrl("blob:http://app/1234")).toBe(true);
    expect(isLocalOnlyUrl("https://prism.example/prism-media/1234")).toBe(true);
    expect(isLocalOnlyUrl("http://127.0.0.1:41234/stream/a")).toBe(true);
    expect(isLocalOnlyUrl("http://localhost:5173/x")).toBe(true);
    expect(isLocalOnlyUrl("http://[::1]:9000/x")).toBe(true);
    expect(isLocalOnlyUrl("https://bucket.s3.amazonaws.com/x?sig")).toBe(false);
    expect(isLocalOnlyUrl("http://192.168.1.20:8420/api/v1/stream/x")).toBe(false);
  });
});

function fakeMedia(readyState: number, paused: boolean) {
  const listeners: (() => void)[] = [];
  const el: SwappableMedia & { fire(): void; plays: number } = {
    src: "blob:old",
    currentTime: 0,
    playbackRate: 1.25,
    readyState,
    paused,
    plays: 0,
    play: vi.fn(async () => {
      el.plays += 1;
      el.paused = false;
    }),
    pause: vi.fn(() => { el.paused = true; }),
    addEventListener: (_t, fn) => listeners.push(fn),
    removeEventListener: (_type, fn) => {
      const index = listeners.indexOf(fn);
      if (index >= 0) listeners.splice(index, 1);
    },
    fire: () => listeners.splice(0).forEach((fn) => fn()),
  };
  return el;
}

describe("swapSource", () => {
  it("waits for metadata before seeking, then resumes playing", () => {
    const el = fakeMedia(0, false);
    swapSource(el, "http://w/api/v1/cast/stream/t", { positionMs: 42_500, rate: 1.25, paused: false });
    expect(el.src).toBe("http://w/api/v1/cast/stream/t");
    expect(el.currentTime).toBe(0);
    el.playbackRate = 1;
    el.fire();
    expect(el.currentTime).toBe(42.5);
    expect(el.playbackRate).toBe(1.25);
    expect(el.plays).toBe(1);
  });

  it("seeks at once when metadata is there, and stays paused when it was paused", () => {
    const el = fakeMedia(1, true);
    swapSource(el, "blob:local", { positionMs: 7000, rate: 1.25, paused: true });
    expect(el.currentTime).toBe(7);
    expect(el.plays).toBe(0);
  });

  it("doesn't seek or play a replacement track when the previous metadata arrives", () => {
    const media = fakeMedia(0, false);
    swapSource(media, "http://w/api/v1/cast/stream/first", { positionMs: 11_000, rate: 1, paused: false });
    media.src = "blob:second";
    media.fire();
    expect(media.currentTime).toBe(0);
    expect(media.plays).toBe(0);
  });

  it("drops a pending seek even when the same source is opened again", () => {
    const media = fakeMedia(0, false);
    const stop = swapSource(media, "blob:local", { positionMs: 8000, rate: 1, paused: false });
    stop();
    swapSource(media, "blob:local", playbackPoint(media));
    media.fire();
    expect(media.currentTime).toBe(0);
    expect(media.plays).toBe(1);
  });

  it("keeps the in-flight seek, speed and playing state when a swap is reversed", () => {
    const media = fakeMedia(0, true);
    const original = { positionMs: 12_345, rate: 1.5, paused: false };
    const stop = swapSource(media, "http://receiver", playbackPoint(media, original));
    media.playbackRate = 1;
    swapSource(media, "blob:old", stop());
    media.fire();
    expect(playbackPoint(media)).toEqual(original);
    expect(media.plays).toBe(1);
  });

  it("uses the receiver's latest position even when it was rewound to zero", () => {
    const media = fakeMedia(1, false);
    const stop = swapSource(media, "http://receiver", { positionMs: 5250, rate: 1, paused: false });
    media.currentTime = 0;
    media.playbackRate = 1.25;
    media.pause();
    expect(stop()).toEqual({ positionMs: 0, rate: 1.25, paused: true });
  });
});

function api(firstReply?: Promise<void>) {
  const revoked: string[] = [];
  const created: unknown[] = [];
  return {
    revoked,
    created,
    createCastLink: vi.fn(async (req: unknown) => {
      created.push(req);
      const number = created.length;
      if (number === 1 && firstReply) await firstReply;
      return {
        id: `link-${number}`, url: `http://w/api/v1/cast/stream/tok${number}`,
        title: "Track", content_type: "audio/mpeg", expires_at: "2030-01-01T00:00:00Z",
      };
    }),
    revokeCastLink: vi.fn(async (id: string) => {
      revoked.push(id);
    }),
  };
}

describe("AirPlayLink", () => {
  it("returns local playback on disconnect without waiting for a pending link", async () => {
    let finish = () => {};
    const service = api(new Promise<void>((resolve) => { finish = resolve; }));
    const link = new AirPlayLink(service);
    const pending = link.sourceFor("track", null, "blob:one");
    link.revoke();
    expect(await pending).toBe("blob:one");
    finish();
    await vi.waitFor(() => expect(service.revoked).toEqual(["link-1"]));
    expect(link.active).toBe(false);
  });

  it("revokes a late response without replacing the new track's link", async () => {
    let finish = () => {};
    const service = api(new Promise<void>((resolve) => { finish = resolve; }));
    const link = new AirPlayLink(service);
    const first = link.sourceFor("first", null, "blob:one");
    const second = await link.sourceFor("second", null, "blob:two");
    finish();
    expect(await first).toBe("blob:one");
    await vi.waitFor(() => expect(service.revoked).toEqual(["link-1"]));
    expect(link.localSourceFor(second)).toBe("blob:two");
    link.revoke();
    expect(service.revoked).toEqual(["link-1", "link-2"]);
  });

  it("ignores an obsolete failure but reports a failed current request", async () => {
    let fail = () => {};
    const service = api(new Promise<void>((_, reject) => { fail = () => reject(new Error("old failure")); }));
    const link = new AirPlayLink(service);
    const first = link.sourceFor("first", null, "blob:one");
    const second = await link.sourceFor("second", null, "blob:two");
    fail();
    expect(await first).toBe("blob:one");
    expect(link.localSourceFor(second)).toBe("blob:two");
    service.createCastLink.mockRejectedValueOnce(new Error("unavailable"));
    await expect(link.sourceFor("third", null, "blob:three")).rejects.toThrow("unavailable");
    expect(link.active).toBe(false);
    expect(service.revoked).toEqual(["link-2"]);
  });

  it("carries the selected file's absolute audio index into a wireless link", async () => {
    const service = api();
    const link = new AirPlayLink(service);
    await link.sourceFor("film", "version", "blob:playlist", 3);
    expect(service.created).toEqual([
      { item_id: "film", media_file_id: "version", receiver: "airplay", audio_stream_index: 3 },
    ]);
  });

  it("mints a signed link for local-only sources and keeps one alive at a time", async () => {
    const a = api();
    const link = new AirPlayLink(a);
    expect(await link.sourceFor("track-1", "file-1", "blob:one")).toBe("http://w/api/v1/cast/stream/tok1");
    expect(a.created).toEqual([{ item_id: "track-1", media_file_id: "file-1", receiver: "airplay" }]);
    expect(link.active).toBe(true);

    // The queue moved on: a new link, and the old one is revoked.
    expect(await link.sourceFor("track-2", null, "http://127.0.0.1:4000/s")).toBe("http://w/api/v1/cast/stream/tok2");
    expect(a.revoked).toEqual(["link-1"]);

    // A source the receiver can fetch itself needs no link.
    expect(await link.sourceFor("track-3", null, "https://bucket/x?sig")).toBe("https://bucket/x?sig");
    expect(a.revoked).toEqual(["link-1", "link-2"]);
    expect(link.active).toBe(false);
  });

  it("revokes when wireless playback ends", async () => {
    const a = api();
    const link = new AirPlayLink(a);
    await link.sourceFor("m", null, "blob:x");
    link.revoke();
    link.revoke();
    expect(a.revoked).toEqual(["link-1"]);
  });
});
