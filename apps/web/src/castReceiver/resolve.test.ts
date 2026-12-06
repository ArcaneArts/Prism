import { describe, expect, it, vi } from "vitest";
import {
  castTokenFromUrl,
  decodeDescriptor,
  encodeDescriptor,
  mediaUrl,
  resolveCastSource,
  type CastDirect,
} from "./resolve";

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
const ENCRYPTED: CastDirect = {
  url: "http://minio.local/bucket/obj?X-Amz-Signature=abc",
  content_type: "video/mp4",
  decryption: DECRYPTION,
  expires_at: "2026-12-06T18:00:00Z",
};

function fetchReturning(status: number, body: unknown): typeof fetch {
  return vi.fn(async () => new Response(typeof body === "string" ? body : JSON.stringify(body), { status })) as unknown as typeof fetch;
}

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
    const r = await resolveCastSource(STREAM, { fetch });
    expect(fetch).toHaveBeenCalledWith("http://prism.local:8420/api/v1/cast/direct/tok_123-abc");
    expect(r).toEqual({ url: ENCRYPTED.url, mode: "direct", note: null });
  });

  it("decrypts on the device through the service worker first", async () => {
    const serviceWorkerUrl = vi.fn(async () => "/cast-receiver/media/x");
    const blobUrl = vi.fn(async () => "blob:nope");
    const r = await resolveCastSource(STREAM, { fetch: fetchReturning(200, ENCRYPTED), serviceWorkerUrl, blobUrl });
    expect(r).toEqual({ url: "/cast-receiver/media/x", mode: "direct-encrypted", note: null });
    expect(blobUrl).not.toHaveBeenCalled();
  });

  it("falls back to a blob, then to the worker with both real errors", async () => {
    const swFails = async () => {
      throw new Error("this receiver has no service workers");
    };
    const blob = await resolveCastSource(STREAM, {
      fetch: fetchReturning(200, ENCRYPTED),
      serviceWorkerUrl: swFails,
      blobUrl: async () => "blob:ok",
    });
    expect(blob.mode).toBe("direct-encrypted");
    expect(blob.url).toBe("blob:ok");

    const worker = await resolveCastSource(STREAM, {
      fetch: fetchReturning(200, ENCRYPTED),
      serviceWorkerUrl: swFails,
      blobUrl: async () => {
        throw new Error("Direct S3 fetch failed (403)");
      },
    });
    expect(worker).toEqual({
      url: STREAM,
      mode: "worker",
      note: "Couldn't decrypt on the receiver: this receiver has no service workers; Direct S3 fetch failed (403)",
    });
  });

  it("plays the worker stream for links without direct delivery, HLS and refusals", async () => {
    expect(await resolveCastSource(STREAM, { fetch: fetchReturning(404, "no direct") })).toEqual({
      url: STREAM,
      mode: "worker",
      note: null,
    });
    const hls = "http://w/api/v1/cast/hls/t/index.m3u8";
    const neverCalled = vi.fn() as unknown as typeof fetch;
    expect((await resolveCastSource(hls, { fetch: neverCalled })).mode).toBe("worker");
    expect(neverCalled).not.toHaveBeenCalled();
    const revoked = await resolveCastSource(STREAM, { fetch: fetchReturning(401, "cast link is invalid, expired or revoked") });
    expect(revoked.note).toBe("Direct S3 refused (401): cast link is invalid, expired or revoked");
  });
});

describe("service worker media URLs", () => {
  it("carry the descriptor round-trip in URL-safe base64", () => {
    const url = mediaUrl(ENCRYPTED);
    expect(url.startsWith(`/cast-receiver/media/${DECRYPTION.source_object_id}?d=`)).toBe(true);
    const encoded = new URL(url, "http://x").searchParams.get("d")!;
    expect(encoded).not.toMatch(/[+/=]/);
    expect(decodeDescriptor<CastDirect>(encoded)).toEqual(ENCRYPTED);
    expect(decodeDescriptor(encodeDescriptor({ title: "Ünïcode ✓" }))).toEqual({ title: "Ünïcode ✓" });
  });
});
