import { describe, expect, it, vi } from "vitest";
import { PRISM_CAST_NAMESPACE, type CastDirect } from "./resolve";
import { startReceiver, type CafLoadRequest, type CafNamespace } from "./receiver";

const STREAM = "http://prism.local:8420/api/v1/cast/stream/tok_abc";
const PLAIN: CastDirect = {
  url: "http://minio.local/bucket/obj?X-Amz-Signature=abc",
  content_type: "video/mp4",
  decryption: null,
  expires_at: "2026-12-06T18:00:00Z",
};

/** A stand-in for the CAF receiver framework that records what the receiver does with it. */
function stubFramework() {
  let loadInterceptor: ((req: CafLoadRequest) => Promise<CafLoadRequest | null> | CafLoadRequest | null) | null = null;
  const errorHandlers: ((e: { detailedErrorCode?: number }) => void)[] = [];
  const sent: unknown[] = [];
  const loads: CafLoadRequest[] = [];
  const startOpts: unknown[] = [];
  const player = {
    setMessageInterceptor: vi.fn((type: string, fn: typeof loadInterceptor) => {
      if (type === "LOAD") loadInterceptor = fn;
    }),
    addEventListener: vi.fn((type: string, fn: (e: { detailedErrorCode?: number }) => void) => {
      if (type === "ERROR") errorHandlers.push(fn);
    }),
    load: vi.fn(async (req: CafLoadRequest) => {
      loads.push(req);
    }),
  };
  const ctx = {
    getPlayerManager: () => player,
    start: vi.fn((opts: unknown) => startOpts.push(opts)),
    sendCustomMessage: vi.fn((_ns: string, _sender: string | undefined, msg: unknown) => sent.push(msg)),
  };
  const cast: CafNamespace = {
    framework: {
      CastReceiverContext: { getInstance: () => ctx },
      messages: { MessageType: { LOAD: "LOAD" } },
      events: { EventType: { ERROR: "ERROR", PLAYING: "PLAYING" } },
      system: { MessageType: { JSON: "JSON" } },
    },
  };
  return {
    cast,
    ctx,
    sent,
    loads,
    startOpts,
    load: (req: CafLoadRequest) => loadInterceptor!(req),
    error: (code?: number) => errorHandlers.forEach((fn) => fn({ detailedErrorCode: code })),
  };
}

const request = (): CafLoadRequest => ({ media: { contentId: STREAM, contentType: "video/mp4" } });

function respond(status: number, body: unknown): typeof fetch {
  return vi.fn(async () => new Response(JSON.stringify(body), { status })) as unknown as typeof fetch;
}

describe("startReceiver", () => {
  it("registers Prism's message namespace when it starts", () => {
    const fw = stubFramework();
    startReceiver(fw.cast, { fetch: respond(404, {}), show: vi.fn() });
    expect(fw.startOpts).toEqual([{ customNamespaces: { [PRISM_CAST_NAMESPACE]: "JSON" } }]);
  });

  it("swaps a direct link's worker URL for the S3 URL and tells the sender", async () => {
    const fw = stubFramework();
    const show = vi.fn();
    startReceiver(fw.cast, { fetch: respond(200, PLAIN), show });
    const out = await fw.load(request());
    expect(out?.media.contentUrl).toBe(PLAIN.url);
    expect(out?.media.contentId).toBe(STREAM);
    expect(show).toHaveBeenCalledWith("direct", null);
    expect(fw.sent).toEqual([{ type: "status", mode: "direct", note: null }]);
  });

  it("decrypts through the service worker when the file is encrypted", async () => {
    const fw = stubFramework();
    const encrypted = { ...PLAIN, decryption: { source_object_id: "x" } };
    const serviceWorkerUrl = vi.fn(async () => "/cast-receiver/media/x?d=abc");
    startReceiver(fw.cast, { fetch: respond(200, encrypted), serviceWorkerUrl, show: vi.fn() });
    const out = await fw.load(request());
    expect(out?.media.contentUrl).toBe("/cast-receiver/media/x?d=abc");
    expect(fw.sent).toEqual([{ type: "status", mode: "direct-encrypted", note: null }]);
  });

  it("plays the worker stream for links that aren't direct", async () => {
    const fw = stubFramework();
    startReceiver(fw.cast, { fetch: respond(404, {}), show: vi.fn() });
    const out = await fw.load(request());
    expect(out?.media.contentUrl).toBe(STREAM);
    expect(fw.sent).toEqual([{ type: "status", mode: "worker", note: null }]);
  });

  it("retries once from the worker stream when the direct copy fails to play", async () => {
    const fw = stubFramework();
    startReceiver(fw.cast, { fetch: respond(200, PLAIN), show: vi.fn() });
    await fw.load(request());
    fw.error(104);
    expect(fw.loads).toHaveLength(1);
    expect(fw.loads[0]!.media.contentUrl).toBe(STREAM);
    expect(fw.loads[0]!.customData).toEqual({ prismFallback: true });
    expect(fw.sent.at(-1)).toEqual({
      type: "status",
      mode: "worker",
      note: "The direct copy failed to play (CAF 104); switched to the server stream",
    });

    // The retried LOAD goes straight to the worker URL without asking for the direct copy again.
    const retried = await fw.load(fw.loads[0]!);
    expect(retried?.media.contentUrl).toBe(STREAM);

    // A second failure is reported, not retried.
    fw.error(110);
    expect(fw.loads).toHaveLength(1);
    expect(fw.sent.at(-1)).toEqual({ type: "status", mode: "error", note: "Playback failed (CAF 110)" });
  });

  it("reports a worker-stream failure without retrying", async () => {
    const fw = stubFramework();
    startReceiver(fw.cast, { fetch: respond(404, {}), show: vi.fn() });
    await fw.load(request());
    fw.error();
    expect(fw.loads).toHaveLength(0);
    expect(fw.sent.at(-1)).toEqual({ type: "status", mode: "error", note: "Playback failed" });
  });

  it("keeps the on-screen status when no sender is connected", async () => {
    const fw = stubFramework();
    fw.ctx.sendCustomMessage.mockImplementation(() => {
      throw new Error("no senders");
    });
    const show = vi.fn();
    startReceiver(fw.cast, { fetch: respond(404, {}), show });
    await expect(fw.load(request())).resolves.toBeTruthy();
    expect(show).toHaveBeenCalledWith("worker", null);
  });
});
