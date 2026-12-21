import { describe, expect, it, vi } from "vitest";
import type { CastLinkResponse } from "@prism/api-client";
import { AirPlayLink, isLocalOnlyUrl, swapSource, type SwappableMedia } from "./airplay";

describe("isLocalOnlyUrl", () => {
  it("flags blob: and loopback sources", () => {
    expect(isLocalOnlyUrl("blob:http://app/1234")).toBe(true);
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
    readyState,
    paused,
    plays: 0,
    play: vi.fn(async () => {
      el.plays += 1;
    }),
    addEventListener: (_t, fn) => listeners.push(fn),
    fire: () => listeners.splice(0).forEach((fn) => fn()),
  };
  return el;
}

describe("swapSource", () => {
  it("waits for metadata before seeking, then resumes playing", () => {
    const el = fakeMedia(0, false);
    swapSource(el, "http://w/api/v1/cast/stream/t", 42.5);
    expect(el.src).toBe("http://w/api/v1/cast/stream/t");
    expect(el.currentTime).toBe(0);
    el.fire();
    expect(el.currentTime).toBe(42.5);
    expect(el.plays).toBe(1);
  });

  it("seeks at once when metadata is there, and stays paused when it was paused", () => {
    const el = fakeMedia(1, true);
    swapSource(el, "blob:local", 7);
    expect(el.currentTime).toBe(7);
    expect(el.plays).toBe(0);
  });
});

function api() {
  let n = 0;
  const revoked: string[] = [];
  const created: unknown[] = [];
  return {
    revoked,
    created,
    createCastLink: vi.fn(async (req: unknown) => {
      created.push(req);
      n += 1;
      return { id: `link-${n}`, url: `http://w/api/v1/cast/stream/tok${n}` } as CastLinkResponse;
    }),
    revokeCastLink: vi.fn(async (id: string) => {
      revoked.push(id);
    }),
  };
}

describe("AirPlayLink", () => {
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
