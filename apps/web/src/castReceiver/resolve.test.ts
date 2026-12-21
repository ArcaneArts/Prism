import { afterEach, describe, expect, it, vi } from "vitest";
import type { CastDirectResponse } from "@prism/api-client";
import { ciphertextSizeForPlaintext, DirectS3TransportError } from "@prism/player";
import { openBrowserMedia } from "../lib/browserMedia";
import { castTokenFromUrl, resolveCastSource, type ResolveDeps } from "./resolve";

const STREAM = "http://prism.local:8420/api/v1/cast/stream/tok_123-abc";
const DECRYPTION = {
  source_object_id: "01900000-0000-7000-8000-00000000000a",
  cipher_suite: "aes256_gcm_v1" as const,
  chunk_size_bytes: 65536,
  plaintext_size_bytes: 1000,
  ciphertext_size_bytes: 1080,
  file_salt_b64: "c2FsdA==",
  file_key_b64: "a2V5",
};
const ENCRYPTED: CastDirectResponse = {
  url: "http://minio.local/bucket/obj?X-Amz-Signature=abc",
  content_type: "video/mp4",
  decryption: DECRYPTION,
  expires_at: new Date(Date.now() + 60000).toISOString(),
};

function fetchReturning(status: number, body: unknown): typeof fetch {
  return vi.fn(async () => new Response(typeof body === "string" ? body : JSON.stringify(body), { status }));
}

const lifetimes: AbortController[] = [];
function resolve(url: string, deps: Pick<ResolveDeps, "fetch"> & Partial<ResolveDeps>) {
  const lifetime = new AbortController();
  lifetimes.push(lifetime);
  return resolveCastSource(url, { serviceWorkerUrl: vi.fn(), blobUrl: vi.fn(), ...deps }, lifetime);
}
afterEach(() => {
  for (const lifetime of lifetimes.splice(0)) lifetime.abort();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("castTokenFromUrl", () => {
  it("reads stream and HLS tokens and ignores other URLs", () => {
    expect(castTokenFromUrl(STREAM)).toEqual({ token: "tok_123-abc", stream: true });
    expect(castTokenFromUrl("http://w/api/v1/cast/hls/xyz/index.m3u8")).toEqual({ token: "xyz", stream: false });
    expect(castTokenFromUrl("http://w/movie.mp4")).toBeNull();
  });
});

describe("resolveCastSource", () => {
  it("asks the worker for the direct copy with the link token", async () => {
    const fetch = fetchReturning(200, { ...ENCRYPTED, decryption: null });
    const result = await resolve(STREAM, { fetch });
    expect(fetch).toHaveBeenCalledWith("http://prism.local:8420/api/v1/cast/direct/tok_123-abc", {
      cache: "no-store", credentials: "omit", signal: lifetimes[0]?.signal,
    });
    expect(result).toEqual({ url: ENCRYPTED.url, mode: "direct", note: null });
  });

  it("decrypts on the device through the service worker first", async () => {
    const serviceWorkerUrl = vi.fn(async () => "/cast-receiver/media/x");
    const blobUrl = vi.fn(async () => "blob:nope");
    const result = await resolve(STREAM, { fetch: fetchReturning(200, ENCRYPTED), serviceWorkerUrl, blobUrl });
    expect(result).toEqual({ url: "/cast-receiver/media/x", mode: "direct-encrypted", note: null });
    expect(blobUrl).not.toHaveBeenCalled();
  });

  it("falls back to a blob, then to the worker with both real errors", async () => {
    const swFails = async () => {
      throw new DirectS3TransportError(`Blocked request to ${ENCRYPTED.url}`);
    };
    const blob = await resolve(STREAM, {
      fetch: fetchReturning(200, ENCRYPTED),
      serviceWorkerUrl: swFails,
      blobUrl: async () => "blob:ok",
    });
    expect(blob.mode).toBe("direct-encrypted");
    expect(blob.url).toBe("blob:ok");

    const worker = await resolve(STREAM, {
      fetch: fetchReturning(200, ENCRYPTED),
      serviceWorkerUrl: swFails,
      blobUrl: async () => {
        throw new Error("Direct S3 fetch failed (403)");
      },
    });
    expect(worker).toEqual({
      url: STREAM,
      mode: "worker",
      note: "Couldn't decrypt on the receiver: Direct storage streaming is unavailable; Direct S3 fetch failed (403)",
    });
  });

  it("plays the worker stream for links without direct delivery, HLS and refusals", async () => {
    expect(await resolve(STREAM, { fetch: fetchReturning(404, "no direct") })).toEqual({
      url: STREAM,
      mode: "worker",
      note: null,
    });
    const hls = "http://w/api/v1/cast/hls/t/index.m3u8";
    const neverCalled = vi.fn<typeof fetch>();
    expect((await resolve(hls, { fetch: neverCalled })).mode).toBe("worker");
    expect(neverCalled).not.toHaveBeenCalled();
    const revoked = await resolve(STREAM, { fetch: fetchReturning(401, `Invalid link: ${STREAM}`) });
    expect(revoked.note).toBe("Direct S3 refused (401)");
  });

  it("never downloads a large file as a blob or reports a signed URL to the sender", async () => {
    const size = 2 * 1024 * 1024;
    const decryption = { ...DECRYPTION, plaintext_size_bytes: size,
      ciphertext_size_bytes: ciphertextSizeForPlaintext(size, DECRYPTION.chunk_size_bytes) };
    const blobUrl = vi.fn();
    const serviceWorkerUrl = vi.fn(async () => { throw new Error(ENCRYPTED.url); });
    const result = await resolve(STREAM, { fetch: fetchReturning(200, { ...ENCRYPTED, decryption }), serviceWorkerUrl, blobUrl });
    expect(result.mode).toBe("worker");
    expect(result.note).not.toContain(ENCRYPTED.url);
    expect(serviceWorkerUrl).toHaveBeenCalledOnce();
    expect(blobUrl).not.toHaveBeenCalled();
  });

  it("refuses expired or malformed credentials before attempting local playback", async () => {
    const serviceWorkerUrl = vi.fn();
    const blobUrl = vi.fn();
    for (const replacement of [{ expires_at: "invalid" }, { expires_at: new Date(0).toISOString() },
      { decryption: { ...DECRYPTION, ciphertext_size_bytes: 1 } }]) {
      const fetch = fetchReturning(200, { ...ENCRYPTED, ...replacement });
      expect((await resolve(STREAM, { fetch, serviceWorkerUrl, blobUrl })).mode).toBe("worker");
    }
    expect(serviceWorkerUrl).not.toHaveBeenCalled();
    expect(blobUrl).not.toHaveBeenCalled();
  });

  it("leaves no worker startup timeout when the receiver has no service worker API", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("window", globalThis);
    vi.stubGlobal("location", new URL(STREAM));
    vi.stubGlobal("navigator", {});
    const result = await resolve(STREAM, {
      fetch: fetchReturning(200, ENCRYPTED), blobUrl: async () => "blob:small",
      serviceWorkerUrl: (direct, signal) => openBrowserMedia({
        target: "cast", url: direct.url, decryption: direct.decryption, contentType: direct.content_type,
        signal, fetch, checkOwner: () => signal.throwIfAborted(),
      }),
    });
    expect(result.url).toBe("blob:small");
    expect(vi.getTimerCount()).toBe(1);
    lifetimes.at(-1)?.abort();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("revokes a small blob on expiry and a late one immediately after stop", async () => {
    vi.useFakeTimers();
    const revoke = vi.spyOn(URL, "revokeObjectURL");
    const fetch = fetchReturning(200, { ...ENCRYPTED, expires_at: new Date(Date.now() + 1000).toISOString() });
    const serviceWorkerUrl = async () => { throw new Error("unavailable"); };
    await resolve(STREAM, { fetch, serviceWorkerUrl, blobUrl: async () => "blob:small" });
    expect(revoke).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1000);
    expect(revoke).toHaveBeenCalledWith("blob:small");
    const late = await resolve(STREAM, {
      fetch: fetchReturning(200, ENCRYPTED), serviceWorkerUrl,
      blobUrl: async (_direct, signal) => {
        lifetimes.at(-1)?.abort();
        expect(signal.aborted).toBe(true);
        return "blob:late";
      },
    });
    expect(revoke).toHaveBeenCalledWith("blob:late");
    expect(late.url).toBe(STREAM);
    expect(vi.getTimerCount()).toBe(0);
  });
});
