import { afterEach, describe, expect, it, vi } from "vitest";
import { PrismClient, type BlockingUpload } from "./client";

describe("admin upload conflicts", () => {
  const client = new PrismClient({ baseUrl: "http://worker" });
  const upload = {
    upload_id: "01234567-89ab-cdef-0123-456789abcdef", relative_path: "films/movie.mp4",
    username: "alex", source_name: "Drive", expires_at: "2026-12-25T00:00:00Z",
  } satisfies BlockingUpload;
  const message = `Finish or cancel upload ${upload.upload_id}`;

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("reports an actionable conflict without triggering cancellation", async () => {
    const send = vi.fn(async () => Response.json({ code: "conflict", message, blocking_upload: upload }, { status: 409 }));
    vi.stubGlobal("fetch", send);
    await expect(client.deleteSource("source")).rejects.toMatchObject({ status: 409, message, blockingUpload: upload });
    expect(send).toHaveBeenCalledTimes(1);
  });

  it.each([
    [403, upload], [409, undefined], [409, null], [409, { ...upload, upload_id: "../user" }],
    [409, { ...upload, username: 42 }], [409, { ...upload, relative_path: "" }],
    [409, { ...upload, source_name: null }], [409, { ...upload, expires_at: "invalid" }],
  ] as const)("keeps ordinary errors for HTTP %i without usable details", async (status, details) => {
    vi.stubGlobal("fetch", async () => Response.json({ code: "conflict", message, blocking_upload: details }, { status }));
    await expect(client.deleteUser("user")).rejects.toMatchObject({ status, message, blockingUpload: undefined });
  });
});

const bytes = new Uint8Array([1, 2, 3, 4]);
const acknowledged = (offset: string) => new Response(null, {
  status: 204, headers: { "Upload-Offset": offset },
});

describe("worker upload chunks", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const client = new PrismClient({ baseUrl: "http://worker", getAccessToken: () => "member" });

  it("checks a manual resume before sending bytes and accepts a late commit", async () => {
    const send = vi.fn<typeof fetch>().mockResolvedValueOnce(acknowledged("4"))
      .mockResolvedValueOnce(new Response(null, { status: 409 }))
      .mockResolvedValueOnce(acknowledged("8"));
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes, { resume: true })).resolves.toMatchObject({ offset: 8 });
    expect(send.mock.calls.map(([, init]) => init?.method)).toEqual(["HEAD", "PATCH", "HEAD"]);
  });

  it("never resumes from a partial or unrelated offset", async () => {
    const send = vi.fn<typeof fetch>().mockResolvedValueOnce(acknowledged("6"));
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes, { resume: true })).rejects.toMatchObject({ status: 409 });
    expect(send.mock.calls.map(([, init]) => init?.method)).toEqual(["HEAD"]);
  });

  it("does not reconcile or resend a cancelled chunk after a disconnect", async () => {
    const controller = new AbortController();
    const send = vi.fn<typeof fetch>(async () => {
      controller.abort();
      throw new TypeError("disconnected");
    });
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes, { signal: controller.signal }))
      .rejects.toMatchObject({ name: "AbortError" });
    expect(send.mock.calls.map(([, init]) => init?.method)).toEqual(["PATCH"]);
  });

  it("checks the committed offset instead of repeating an acknowledged chunk", async () => {
    const send = vi.fn<typeof fetch>().mockRejectedValueOnce(new TypeError("reset"))
      .mockResolvedValueOnce(acknowledged("8"));
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes)).resolves.toMatchObject({ offset: 8 });
    expect(send.mock.calls.map(([, init]) => init?.method)).toEqual(["PATCH", "HEAD"]);
    const [url, head] = send.mock.calls[1] ?? [];
    expect(url).toBe("http://worker/api/v1/uploads/job");
    expect(new Headers(head?.headers).get("Authorization")).toBe("Bearer member");
    expect(head?.cache).toBe("no-store");
    expect(head?.body).toBeUndefined();
  });

  it("reconciles a delayed commit that wins the race against the retry", async () => {
    const send = vi.fn<typeof fetch>().mockResolvedValueOnce(new Response(null, { status: 504 }))
      .mockResolvedValueOnce(acknowledged("4"))
      .mockResolvedValueOnce(new Response(null, { status: 409 }))
      .mockResolvedValueOnce(acknowledged("8"));
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes)).resolves.toMatchObject({ offset: 8 });
    expect(send.mock.calls.map(([, init]) => init?.method)).toEqual(["PATCH", "HEAD", "PATCH", "HEAD"]);
  });

  it.each(["", "4.0", "0x08", "3", "6", "9", "9007199254740993"])("stops on unexpected offset %s", async (offset) => {
    const send = vi.fn<typeof fetch>().mockRejectedValueOnce(new TypeError("disconnected"))
      .mockResolvedValueOnce(acknowledged(offset));
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes)).rejects.toMatchObject({ status: 409 });
    expect(send).toHaveBeenCalledTimes(2);
  });

  it("never sends a chunk more than twice after repeated connection loss", async () => {
    const send = vi.fn<typeof fetch>(async (_url, init) => {
      if (init?.method === "HEAD") return acknowledged("4");
      throw new TypeError("reset");
    });
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes)).rejects.toThrow("reset");
    expect(send.mock.calls.map(([, init]) => init?.method)).toEqual(["PATCH", "HEAD", "PATCH", "HEAD"]);
  });

  it("rejects a successful response without the exact next offset", async () => {
    const send = vi.fn<typeof fetch>().mockResolvedValueOnce(acknowledged("4"))
      .mockResolvedValueOnce(new Response(null, { status: 204 }));
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes)).rejects.toMatchObject({ status: 409 });
    await expect(client.patchUploadChunk("job", 4, bytes)).rejects.toMatchObject({ status: 409 });
    expect(send).toHaveBeenCalledTimes(2);
  });

  it.each([403, 409, 413])("does not assume a rejected first PATCH (%i) was ours", async (status) => {
    const send = vi.fn(async () => new Response(null, { status }));
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes)).rejects.toMatchObject({ status });
    expect(send).toHaveBeenCalledTimes(1);
  });

  it("stops if access was revoked between a lost reply and HEAD", async () => {
    const send = vi.fn<typeof fetch>().mockRejectedValueOnce(new TypeError("disconnected"))
      .mockResolvedValueOnce(new Response(null, { status: 403 }));
    vi.stubGlobal("fetch", send);
    await expect(client.patchUploadChunk("job", 4, bytes)).rejects.toMatchObject({ status: 403 });
    expect(send).toHaveBeenCalledTimes(2);
  });

  it("uses authenticated relay HEAD before resending bytes, even across token refresh", async () => {
    const methods: string[] = [];
    let token = "stale";
    const linked = new PrismClient({
      baseUrl: "http://worker", relayUrl: "https://relay", relayLinkageKeyId: "key-id", relayLinkageKey: "secret",
      getAccessToken: () => token, onUnauthorized: async () => (token = "fresh"),
    });
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (url.endsWith("/_relay/challenge")) return Response.json({ nonce_hex: "00112233445566778899aabbccddeeff" });
      if (url.endsWith("/_relay/auth")) return Response.json({ relay_session_token: "relay-session" });
      if (url.startsWith("http://worker/")) throw new TypeError("LAN unavailable");
      expect(url).toBe("https://relay/api/v1/uploads/job");
      const headers = new Headers(init?.headers);
      expect(headers.get("X-Prism-Relay-Token")).toBe("relay-session");
      methods.push(`${init?.method} ${headers.get("Authorization")}`);
      if (token === "stale") return new Response(null, { status: 401 });
      if (init?.method === "HEAD") return acknowledged("4");
      expect(headers.get("Upload-Offset")).toBe("4");
      expect(new Uint8Array(await new Response(init?.body).arrayBuffer())).toEqual(bytes);
      return acknowledged("8");
    });
    await expect(linked.patchUploadChunk("job", 4, bytes)).resolves.toMatchObject({ offset: 8 });
    expect(methods).toEqual(["HEAD Bearer stale", "HEAD Bearer fresh", "PATCH Bearer fresh"]);
  });
});
