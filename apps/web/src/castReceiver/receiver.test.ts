import { assert, describe, expect, it, vi } from "vitest";
import type { CastDirectResponse } from "@prism/api-client";
import { PRISM_CAST_NAMESPACE } from "./resolve";
import { startReceiver, type CafLoadRequest, type CafNamespace, type CafPlayerManager, type ReceiverDeps } from "./receiver";

const STREAM = "http://prism.local:8420/api/v1/cast/stream/tok_abc";
const PLAIN: CastDirectResponse = {
  url: "http://minio.local/bucket/obj?X-Amz-Signature=abc",
  content_type: "video/mp4",
  decryption: null,
  expires_at: new Date(Date.now() + 60000).toISOString(),
};

/** A stand-in for the CAF receiver framework that records what the receiver does with it. */
function stubFramework() {
  let loadInterceptor: Parameters<CafPlayerManager["setMessageInterceptor"]>[1] = () => { throw new Error("No LOAD handler"); };
  const handlers = new Map<string, Parameters<CafPlayerManager["addEventListener"]>[1]>();
  const sent: unknown[] = [];
  const loads: CafLoadRequest[] = [];
  const startOpts: unknown[] = [];
  const player = {
    setMessageInterceptor: vi.fn((type: string, fn: typeof loadInterceptor) => {
      if (type === "LOAD") loadInterceptor = fn;
    }),
    addEventListener: vi.fn<CafPlayerManager["addEventListener"]>((type, fn) => handlers.set(type, fn)),
    getCurrentTimeSec: vi.fn(() => 0),
    getPlayerState: vi.fn(() => "IDLE"),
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
      messages: { MessageType: { LOAD: "LOAD" }, PlayerState: { PAUSED: "PAUSED", PLAYING: "PLAYING" } },
      events: {
        EventType: { ERROR: "ERROR", REQUEST_STOP: "REQUEST_STOP", MEDIA_FINISHED: "MEDIA_FINISHED" },
        EndedReason: { END_OF_STREAM: "END_OF_STREAM", STOPPED: "STOPPED", SENDER_STOPPED: "SENDER_STOPPED" },
      },
      system: { MessageType: { JSON: "JSON" } },
    },
  };
  return {
    start: (fetch: typeof globalThis.fetch, overrides?: Partial<ReceiverDeps>) => startReceiver(cast, {
      fetch, show: vi.fn(), serviceWorkerUrl: vi.fn(), blobUrl: vi.fn(), ...overrides,
    }),
    player,
    ctx,
    sent,
    loads,
    startOpts,
    load: (req: CafLoadRequest) => loadInterceptor(req),
    error: (code?: number) => handlers.get("ERROR")?.({ detailedErrorCode: code }),
    stop: () => handlers.get("REQUEST_STOP")?.({}),
    finish: (endedReason: string) => handlers.get("MEDIA_FINISHED")?.({ endedReason }),
  };
}

const request = (): CafLoadRequest => ({ media: { contentId: STREAM, contentType: "video/mp4" } });

function respond(status: number, body: unknown): typeof fetch {
  return vi.fn(async () => new Response(JSON.stringify(body), { status }));
}

describe("startReceiver", () => {
  it("registers Prism's message namespace when it starts", () => {
    const fw = stubFramework();
    fw.start(respond(404, {}));
    expect(fw.startOpts).toEqual([{ customNamespaces: { [PRISM_CAST_NAMESPACE]: "JSON" } }]);
  });

  it("swaps a direct link's worker URL for the S3 URL and tells the sender", async () => {
    const fw = stubFramework();
    const show = vi.fn();
    fw.start(respond(200, PLAIN), { show });
    const out = await fw.load(request());
    expect(out?.media.contentUrl).toBe(PLAIN.url);
    expect(out?.media.contentId).toBe(STREAM);
    expect(show).toHaveBeenCalledWith("direct", null);
    expect(fw.sent).toEqual([{ type: "status", mode: "direct", note: null }]);
  });

  it.each(["END_OF_STREAM", "STOPPED", "SENDER_STOPPED"])("retires the local stream on %s", async (reason) => {
    const fw = stubFramework();
    const encrypted: CastDirectResponse = { ...PLAIN, decryption: {
      source_object_id: "01900000-0000-7000-8000-00000000000a", cipher_suite: "aes256_gcm_v1",
      chunk_size_bytes: 65536, plaintext_size_bytes: 1000, ciphertext_size_bytes: 1080,
      file_salt_b64: "c2FsdA==", file_key_b64: "a2V5",
    } };
    const serviceWorkerUrl = vi.fn<ReceiverDeps["serviceWorkerUrl"]>().mockResolvedValue("/cast-receiver/media/opaque");
    fw.start(respond(200, encrypted), { serviceWorkerUrl });
    const out = await fw.load(request());
    expect(out?.media.contentUrl).toBe("/cast-receiver/media/opaque");
    expect(fw.sent).toEqual([{ type: "status", mode: "direct-encrypted", note: null }]);
    const signal = serviceWorkerUrl.mock.calls[0]?.[1];
    fw.finish("INTERRUPTED");
    expect(signal?.aborted).toBe(false);
    fw.finish(reason);
    expect(signal?.aborted).toBe(true);
    fw.error(104);
    expect(fw.loads).toHaveLength(0);
  });

  it.each(["stop", "replace"])("ignores a delayed credential response after %s", async (action) => {
    const fw = stubFramework();
    let complete = () => {};
    const fetch = vi.fn<typeof globalThis.fetch>().mockImplementationOnce(() => new Promise(resolve => {
      complete = () => resolve(Response.json(PLAIN));
    })).mockImplementation(respond(404, {}));
    fw.start(fetch);
    const pending = fw.load(request());
    if (action === "stop") fw.stop();
    else await fw.load(request());
    expect(fetch.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
    complete();
    expect(await pending).toBeNull();
    expect(fw.sent).toEqual(action === "stop" ? [] : [{ type: "status", mode: "worker", note: null }]);
  });

  it("plays the worker stream for links that aren't direct", async () => {
    const fw = stubFramework();
    fw.start(respond(404, {}));
    const out = await fw.load(request());
    expect(out?.media.contentUrl).toBe(STREAM);
    expect(fw.sent).toEqual([{ type: "status", mode: "worker", note: null }]);
  });

  it("retries once from the worker stream when the direct copy fails to play", async () => {
    const fw = stubFramework();
    fw.start(respond(200, PLAIN));
    await fw.load(request());
    fw.player.getCurrentTimeSec.mockReturnValue(8.25);
    fw.player.getPlayerState.mockReturnValue("PAUSED");
    fw.error(104);
    expect(fw.loads).toHaveLength(1);
    const [retry] = fw.loads;
    assert(retry);
    expect(retry.media.contentUrl).toBe(STREAM);
    expect(retry.customData).toEqual({ prismFallback: 1 });
    expect(retry.currentTime).toBe(8.25);
    expect(retry.autoplay).toBe(false);
    expect(fw.sent.at(-1)).toEqual({
      type: "status",
      mode: "worker",
      note: "The direct copy failed to play (CAF 104); switched to the server stream",
    });

    // The retried LOAD goes straight to the worker URL without asking for the direct copy again.
    const retried = await fw.load(retry);
    expect(retried?.media.contentUrl).toBe(STREAM);

    // A second failure is reported, not retried.
    fw.error(110);
    expect(fw.loads).toHaveLength(1);
    expect(fw.sent.at(-1)).toEqual({ type: "status", mode: "error", note: "Playback failed (CAF 110)" });
  });

  it("ignores a previous worker retry even when replaying the same item", async () => {
    const fw = stubFramework();
    fw.start(respond(200, PLAIN));
    await fw.load({ ...request(), autoplay: false });
    fw.player.getPlayerState.mockReturnValue("PLAYING");
    fw.error();
    const [retry] = fw.loads;
    assert(retry);
    expect(retry.autoplay).toBe(true);
    await fw.load(request());
    fw.error();
    expect(await fw.load(retry)).toBeNull();
    expect(fw.loads).toHaveLength(2);
  });

  it("reports a rejected fallback once without leaking its URL", async () => {
    const fw = stubFramework();
    fw.start(respond(200, PLAIN));
    await fw.load({ ...request(), currentTime: 24 });
    fw.player.load.mockRejectedValueOnce(new Error(STREAM));
    fw.error(104);
    await vi.waitFor(() => expect(fw.sent.at(-1)).toEqual({
      type: "status", mode: "error", note: "The server stream failed to play",
    }));
    fw.error(110);
    expect(fw.player.load).toHaveBeenCalledOnce();
    expect(fw.player.load.mock.calls[0]?.[0].currentTime).toBe(24);
    expect(fw.sent).toHaveLength(3);
  });

  it("reports a worker-stream failure without retrying", async () => {
    const fw = stubFramework();
    fw.start(respond(404, {}));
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
    fw.start(respond(404, {}), { show });
    await expect(fw.load(request())).resolves.toBeTruthy();
    expect(show).toHaveBeenCalledWith("worker", null);
  });
});
