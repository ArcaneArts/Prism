import { describe, expect, it, vi, afterEach } from "vitest";
import { PrismClient } from "./client";

describe("PrismClient direct-first and 1:1 relay fallback", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("uses direct connection when reachable and never touches relay", async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      new Response(JSON.stringify({ worker_id: "w1" }), { status: 200 })
    );
    vi.stubGlobal("fetch", fetchMock);

    const client = new PrismClient({
      baseUrl: "http://192.168.1.50:8420",
      relayUrl: "https://relay.example.com",
      relayLinkageKeyId: "rlk_abc",
      relayLinkageKey: "secret-linkage-key",
    });

    const res = await client.request<{ worker_id: string }>("GET", "/api/v1/info");
    expect(res.worker_id).toBe("w1");
    expect(client.isUsingRelay).toBe(false);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0]?.[0]).toBe("http://192.168.1.50:8420/api/v1/info");
  });

  it("falls back to 1:1 relay with WebCrypto HMAC-SHA256 proof when direct is unreachable", async () => {
    const calls: Array<{ url: string; headers?: HeadersInit }> = [];
    const fetchMock = vi.fn().mockImplementation(async (url: string, init?: RequestInit) => {
      calls.push({ url, headers: init?.headers });
      if (url.startsWith("http://192.168.1.50:8420")) {
        throw new TypeError("Failed to fetch (LAN unreachable)");
      }
      if (url === "https://relay.example.com/_relay/challenge") {
        return new Response(JSON.stringify({ nonce_hex: "00112233445566778899aabbccddeeff" }), {
          status: 200,
        });
      }
      if (url === "https://relay.example.com/_relay/auth") {
        const body = JSON.parse(String(init?.body)) as {
          key_id: string;
          nonce_hex: string;
          proof_hex: string;
        };
        expect(body.key_id).toBe("rlk_abc");
        expect(body.proof_hex).toMatch(/^[0-9a-f]{64}$/);
        return new Response(JSON.stringify({ relay_session_token: "rtok_123" }), {
          status: 200,
        });
      }
      if (url === "https://relay.example.com/api/v1/info") {
        const headers = new Headers(init?.headers);
        expect(headers.get("X-Prism-Relay-Token")).toBe("rtok_123");
        return new Response(JSON.stringify({ worker_id: "w1" }), { status: 200 });
      }
      throw new Error(`unexpected URL ${url}`);
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = new PrismClient({
      baseUrl: "http://192.168.1.50:8420",
      relayUrl: "https://relay.example.com",
      relayLinkageKeyId: "rlk_abc",
      relayLinkageKey: "secret-linkage-key",
    });

    const res = await client.request<{ worker_id: string }>("GET", "/api/v1/info");
    expect(res.worker_id).toBe("w1");
    expect(client.isUsingRelay).toBe(true);
    expect(calls.map((c) => c.url)).toEqual([
      "http://192.168.1.50:8420/api/v1/info",
      "https://relay.example.com/_relay/challenge",
      "https://relay.example.com/_relay/auth",
      "https://relay.example.com/api/v1/info",
    ]);
  });
});
