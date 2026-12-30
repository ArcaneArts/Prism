import { describe, expect, it, vi, afterEach } from "vitest";
import { PrismClient } from "./client";

describe("library membership", () => {
  afterEach(() => { vi.unstubAllGlobals(); });

  it("keeps the general list unfiltered and sends browse scopes to the catalog", async () => {
    const request = vi.fn<typeof fetch>().mockImplementation(async () => Response.json([]));
    vi.stubGlobal("fetch", request);
    const client = new PrismClient({ baseUrl: "http://worker" });
    await client.getLibraries();
    const scopes = ["video_podcasts", "audio_podcasts", "listen", "albums", "songs", "artists", "genres"] as const;
    for (const scope of scopes) await client.getLibraries(scope);
    expect(request.mock.calls.map(([url, init]) => [init?.method, url])).toEqual([
      ["GET", "http://worker/api/v1/libraries"],
      ...scopes.map((scope) => ["GET", `http://worker/api/v1/libraries?browse=${scope}`]),
    ]);
  });
});

describe("Watch catalog deadlines", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("aborts a stalled first page and lets a fresh request load", async () => {
    vi.useFakeTimers();
    const page = { items: [], total: 0, genres: [], decades: [] };
    const fetchMock = vi.fn<typeof fetch>()
      .mockImplementationOnce(() => new Promise(() => {}))
      .mockResolvedValueOnce(Response.json(page));
    vi.stubGlobal("fetch", fetchMock);
    const client = new PrismClient({ baseUrl: "http://worker" });
    const stalled = expect(client.browseMovies()).rejects.toMatchObject({ name: "TimeoutError" });
    await vi.advanceTimersByTimeAsync(15_000);
    await stalled;
    expect(fetchMock.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
    await expect(client.browseMovies()).resolves.toEqual(page);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("stops waiting for a shared refresh without replaying the expired request", async () => {
    vi.useFakeTimers();
    let finish!: (token: string) => void;
    const refresh = new Promise<string>((resolve) => { finish = resolve; });
    const client = new PrismClient({ baseUrl: "http://worker", onUnauthorized: () => refresh });
    const fetchMock = vi.fn<typeof fetch>().mockResolvedValueOnce(new Response(null, { status: 401 }))
      .mockResolvedValueOnce(Response.json([]));
    vi.stubGlobal("fetch", fetchMock);
    const stalled = expect(client.getWatchHome()).rejects.toMatchObject({ name: "TimeoutError" });
    await vi.advanceTimersByTimeAsync(15_000);
    await stalled;
    finish("renewed");
    await expect(client.getLibraries()).resolves.toEqual([]);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});

describe("upload completion retries", () => {
  const request = { parts: [{ part_number: 1, etag: "abc" }], expected_blake3: null };
  const result = { upload_id: "session", source_object_id: "file", item_ids: ["movie"] };
  const client = new PrismClient({ baseUrl: "http://worker" });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it.each(["reset", "truncated", "gateway"])("repeats only the finish request after %s", async (failure) => {
    const fetchMock = vi.fn<typeof fetch>().mockImplementationOnce(async () => {
      if (failure === "reset") throw new TypeError("connection lost");
      if (failure === "truncated") return new Response('{"upload_id":', { status: 201 });
      return new Response(null, { status: 504 });
    }).mockResolvedValueOnce(Response.json(result, { status: 201 }));
    vi.stubGlobal("fetch", fetchMock);
    await expect(client.completeUpload("session", request)).resolves.toEqual(result);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    for (const [url, init] of fetchMock.mock.calls) {
      expect(url).toBe("http://worker/api/v1/uploads/session/complete");
      expect(init?.method).toBe("POST");
      expect(init?.body).toBe(JSON.stringify(request));
    }
  });

  it.each([400, 401, 403, 404, 409, 429, 500, 502, 503, 504])("bounds retries for HTTP %i", async (status) => {
    const fetchMock = vi.fn(async () => new Response(null, { status }));
    vi.stubGlobal("fetch", fetchMock);
    await expect(client.completeUpload("session", request)).rejects.toMatchObject({ status });
    expect(fetchMock).toHaveBeenCalledTimes([502, 503, 504].includes(status) ? 2 : 1);
  });

  it("does not retry cancellation", async () => {
    const error = new DOMException("cancelled", "AbortError");
    const fetchMock = vi.fn().mockRejectedValue(error);
    vi.stubGlobal("fetch", fetchMock);
    await expect(client.completeUpload("session", request)).rejects.toBe(error);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});

describe("PrismClient direct-first and 1:1 relay fallback", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("restricts account tokens to direct file URLs and keeps signed files on their relay", () => {
    const client = new PrismClient({
      baseUrl: "http://worker", relayUrl: "https://relay", relayLinkageKeyId: "key", relayLinkageKey: "link",
    });
    const direct = { stream_url: "/api/v1/stream/file", media_file_id: "file", session_id: "play" };
    expect(client.workerStreamUrl(direct, "a+b")).toBe("http://worker/api/v1/stream/file?token=a%2Bb");
    const signed = { ...direct, stream_url: "/api/v1/stream/play/native/private" };
    expect(client.workerStreamUrl(signed, "a+b")).toBe("https://relay/api/v1/stream/play/native/private");
    expect(() => client.workerStreamUrl({ ...signed, session_id: "other" }, "a+b")).toThrow();
    expect(() => client.workerStreamUrl({ ...direct, stream_url: "https://unrelated/file" }, "a+b")).toThrow();
    client.resetSession();
    expect(() => client.workerStreamUrl(signed, "a+b")).toThrow();
  });

  it("gives players a link without the account token, or the token for an older worker", () => {
    const client = new PrismClient({
      baseUrl: "http://worker", relayUrl: "https://relay", relayLinkageKeyId: "key", relayLinkageKey: "link",
      getAccessToken: () => "a+b",
    });
    const older = { stream_url: "/api/v1/stream/file", media_file_id: "file", session_id: "play" };
    expect(client.playerStreamUrl(older)).toBe("http://worker/api/v1/stream/file?token=a%2Bb");
    const link = "/api/v1/stream/play/native/private";
    expect(client.playerStreamUrl({ ...older, native_stream_url: link })).toBe("http://worker" + link);
    expect(client.playerStreamUrl({ ...older, stream_url: link, native_stream_url: link })).toBe("https://relay" + link);
    for (const path of ["https://unrelated/file", "/api/v1/stream/other/native/private"]) {
      expect(() => client.playerStreamUrl({ ...older, native_stream_url: path })).toThrow();
    }
  });

  it("keeps native subtitle links on the issuing server and rejects unrelated paths", () => {
    const client = new PrismClient({
      baseUrl: "http://worker", relayUrl: "https://relay", relayLinkageKeyId: "key", relayLinkageKey: "link",
    });
    const resolve = (url: string) => client.workerSubtitleUrl("play", { id: "english", url }, "a+b");
    const direct = "/api/v1/subtitles/english?format=vtt";
    const linked = "/api/v1/subtitles/play/native/private/english";
    expect(resolve(direct)).toBe("http://worker" + direct + "&token=a%2Bb");
    expect(resolve(linked)).toBe("https://relay" + linked);
    for (const other of ["https://unrelated" + direct, linked + "?extra", linked + "/more",
                         linked.replace("play", "other"), linked.replace("english", "another")]) {
      expect(resolve(other)).toBeNull();
    }
    client.resetSession();
    expect(resolve(linked)).toBeNull();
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
      if (url.startsWith("https://relay.example.com/api/v1/artifacts/")) {
        const headers = new Headers(init?.headers);
        expect(headers.get("X-Prism-Relay-Token")).toBe("rtok_123");
        expect(headers.get("Authorization")).toBe("Bearer viewer");
        expect(init?.cache).toBe("no-store");
        return url.endsWith("/vtt")
          ? new Response("WEBVTT")
          : new Response(new Uint8Array([255, 216, 255]), { headers: { "Content-Type": "image/jpeg" } });
      }
      throw new Error(`unexpected URL ${url}`);
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = new PrismClient({
      baseUrl: "http://192.168.1.50:8420",
      getAccessToken: () => "viewer",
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
    const preview = await client.getTrickplay("vtt", "sprite", new AbortController().signal);
    expect(calls.slice(4).map((call) => call.url)).toEqual([
      "https://relay.example.com/api/v1/artifacts/vtt",
      "https://relay.example.com/api/v1/artifacts/sprite",
    ]);
    expect(preview.vtt).toBe("WEBVTT");
    expect(preview.sprite.type).toBe("image/jpeg");
    expect(new Uint8Array(await preview.sprite.arrayBuffer())).toEqual(new Uint8Array([255, 216, 255]));
    const cover = client.absoluteUrl("/api/v1/artifacts/abcd-1234");
    const image = await client.loadRelayArtwork(cover, new AbortController().signal);
    expect(image.type).toBe("image/jpeg");
    expect(calls.at(-1)?.url).toBe(cover);
    for (const untrusted of [cover + "?token=bad", cover + "/another", "https://unrelated/api/v1/artifacts/abc"]) {
      expect(client.relayArtworkPath(untrusted)).toBeNull();
    }
    client.resetSession();
    await expect(client.loadRelayArtwork(cover, new AbortController().signal)).rejects.toThrow("relay connection changed");
    expect(calls).toHaveLength(7);
  });

  it.each(["POST", "PATCH"])("does not repeat an ambiguous %s, but permits later writes on a linked relay", async (method) => {
    const client = new PrismClient({
      baseUrl: "http://worker", relayUrl: "https://relay", relayLinkageKeyId: "key", relayLinkageKey: "link",
    });
    const lost = new TypeError("lost reply");
    const send = vi.fn<typeof fetch>().mockRejectedValueOnce(lost).mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValueOnce(Response.json({ nonce_hex: "00112233445566778899aabbccddeeff" }))
      .mockResolvedValueOnce(Response.json({ relay_session_token: "linked" }))
      .mockResolvedValueOnce(Response.json({ worker_id: "home" }))
      .mockResolvedValueOnce(Response.json({ saved: true }));
    vi.stubGlobal("fetch", send);
    await expect(client.request(method, "/first")).rejects.toBe(lost);
    expect(send).toHaveBeenCalledTimes(1);
    expect(await client.getInfo()).toEqual({ worker_id: "home" });
    expect(await client.request(method, "/second")).toEqual({ saved: true });
    expect(send.mock.calls.at(-1)?.[0]).toBe("https://relay/second");
    expect(new Headers(send.mock.calls.at(-1)?.[1]?.headers).get("X-Prism-Relay-Token")).toBe("linked");
  });

  it("keeps the playback request ID through fallback and separates independent opens", async () => {
    const client = new PrismClient({
      baseUrl: "http://worker", relayUrl: "https://relay", relayLinkageKeyId: "key", relayLinkageKey: "link",
    });
    const attempts: Array<string | null> = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      if (url.endsWith("/_relay/challenge")) return Response.json({ nonce_hex: "00112233445566778899aabbccddeeff" });
      if (url.endsWith("/_relay/auth")) return Response.json({ relay_session_token: "linked" });
      attempts.push(new Headers(init.headers).get("X-Prism-Playback-Request"));
      if (attempts.length === 2) throw new TypeError("lost response");
      return Response.json({});
    });
    for (let count = 0; count < 3; count++) await client.request("POST", "/api/v1/playback/session", {}, true, {
      onDirectFailure: "relay",
    });
    expect(attempts[0]).toBeTruthy();
    expect(attempts[1]).toBeTruthy();
    expect(attempts[0]).not.toBe(attempts[1]);
    expect(attempts[2]).toBe(attempts[1]);
    expect(attempts[3]).toBeNull();
  });

  it("does not repeat a worker refusal or discard the linked session", async () => {
    const client = new PrismClient({
      baseUrl: "http://worker", relayUrl: "https://relay", relayLinkageKeyId: "key", relayLinkageKey: "link",
    });
    const send = vi.fn<typeof fetch>()
      .mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValueOnce(Response.json({ nonce_hex: "00112233445566778899aabbccddeeff" }))
      .mockResolvedValueOnce(Response.json({ relay_session_token: "linked" }))
      .mockResolvedValueOnce(Response.json({ code: "forbidden", message: "No access" }, { status: 403 }))
      .mockResolvedValueOnce(Response.json({ worker_id: "home" }));
    vi.stubGlobal("fetch", send);
    await expect(client.renewPlaybackSession("song")).rejects.toMatchObject({ status: 403, message: "No access" });
    expect(await client.getInfo()).toEqual({ worker_id: "home" });
    expect(send).toHaveBeenCalledTimes(5);
    expect(new Headers(send.mock.calls[4]?.[1]?.headers).get("X-Prism-Relay-Token")).toBe("linked");
  });

  it("limits relay authentication retries and keeps relay rejection separate from account auth", async () => {
    const client = new PrismClient({
      baseUrl: "http://worker", relayUrl: "https://relay", relayLinkageKeyId: "key", relayLinkageKey: "link",
    });
    const send = vi.fn<typeof fetch>(async (url) => {
      if (String(url).startsWith("http://worker/")) throw new TypeError("offline");
      if (String(url).endsWith("/_relay/challenge")) return Response.json({ nonce_hex: "00112233445566778899aabbccddeeff" });
      if (String(url).endsWith("/_relay/auth")) return Response.json({ relay_session_token: "linked" });
      return new Response(null, { status: 403, headers: { "X-Prism-Relay-Auth": "required" } });
    });
    vi.stubGlobal("fetch", send);
    await expect(client.getInfo()).rejects.toMatchObject({ status: 403, code: "relay_auth_failed" });
    expect(send).toHaveBeenCalledTimes(7);
    expect(client.isUsingRelay).toBe(false);
  });

  it.each(["profile", "player"])("discards late subtitle data when the %s changes", async (owner) => {
    const client = new PrismClient({ baseUrl: "http://worker", getAccessToken: () => "viewer" });
    const player = new AbortController();
    const response = new Response("WEBVTT");
    const read = response.blob.bind(response);
    vi.spyOn(response, "blob").mockImplementation(async () => {
      const data = await read();
      if (owner === "profile") client.resetSession();
      else player.abort();
      return data;
    });
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      expect(url).toBe("http://worker/api/v1/subtitles/sidecar?format=vtt");
      expect(init.cache).toBe("no-store");
      expect(new Headers(init.headers).get("Authorization")).toBe("Bearer viewer");
      expect(init.signal).toBe(player.signal);
      return response;
    });
    await expect(client.getSubtitleVtt("sidecar", player.signal)).rejects.toMatchObject({ name: "AbortError" });
  });

  it("asks again for a track inside a video until the worker has read it", async () => {
    vi.useFakeTimers();
    try {
      const client = new PrismClient({ baseUrl: "http://worker" });
      const player = new AbortController();
      const replies = [202, 202, 200, 202];
      const fetchMock = vi.fn(async () => {
        const status = replies.shift();
        return new Response(status === 200 ? "WEBVTT" : null, { status });
      });
      vi.stubGlobal("fetch", fetchMock);
      const track = client.getEmbeddedSubtitleVtt("film", 3, player.signal);
      await vi.advanceTimersByTimeAsync(2000);
      expect(await (await track).text()).toBe("WEBVTT");
      expect(fetchMock.mock.calls).toHaveLength(3);
      expect(fetchMock).toHaveBeenLastCalledWith("http://worker/api/v1/subtitles/film/3", expect.anything());

      const closed = expect(client.getEmbeddedSubtitleVtt("film", 3, player.signal)).rejects.toMatchObject({ name: "AbortError" });
      await vi.advanceTimersByTimeAsync(500);
      player.abort();
      await vi.advanceTimersByTimeAsync(1000);
      await closed;
      expect(fetchMock.mock.calls).toHaveLength(4);
    } finally {
      vi.useRealTimers();
    }
  });

  it("cancels both preview requests without switching to the relay", async () => {
    const controller = new AbortController();
    const requests: string[] = [];
    vi.stubGlobal("fetch", (url: string, init: RequestInit) => {
      requests.push(url);
      expect(init.signal).toBe(controller.signal);
      return new Promise<Response>((_, reject) => {
        controller.signal.addEventListener("abort", () => reject(controller.signal.reason));
      });
    });
    const client = new PrismClient({
      baseUrl: "http://worker",
      relayUrl: "https://relay.example.com",
      relayLinkageKeyId: "rlk_abc",
      relayLinkageKey: "secret-linkage-key",
    });
    const preview = client.getTrickplay("vtt", "sprite", controller.signal);
    controller.abort();
    await expect(preview).rejects.toMatchObject({ name: "AbortError" });
    expect(requests).toEqual(["http://worker/api/v1/artifacts/vtt", "http://worker/api/v1/artifacts/sprite"]);
    expect(client.isUsingRelay).toBe(false);
  });
});

describe("PrismClient after the session is revoked", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const unauthorized = () =>
    new Response(JSON.stringify({ code: "unauthorized", message: "session revoked" }), { status: 401 });

  it("tries one refresh, never retries the refresh itself, and gives up", async () => {
    const fetchMock = vi.fn().mockImplementation(async () => unauthorized());
    vi.stubGlobal("fetch", fetchMock);
    let cleared = 0;
    const client: PrismClient = new PrismClient({
      baseUrl: "http://worker",
      getAccessToken: () => "stale",
      onUnauthorized: async () => {
        try {
          return (await client.refresh("rt")).access_token;
        } catch {
          cleared += 1;
          return null;
        }
      },
    });

    await expect(client.request("GET", "/api/v1/watch/home")).rejects.toMatchObject({ status: 401 });
    const urls = fetchMock.mock.calls.map((c) => String(c[0]));
    expect(urls).toEqual(["http://worker/api/v1/watch/home", "http://worker/api/v1/auth/refresh"]);
    expect(cleared).toBe(1);
  });

  it("shares one refresh between requests that hit 401 together", async () => {
    let refreshes = 0;
    let token = "stale";
    const fetchMock = vi.fn().mockImplementation(async (url: string, init?: RequestInit) => {
      if (url.endsWith("/api/v1/auth/refresh")) {
        refreshes += 1;
        await new Promise((r) => setTimeout(r, 5));
        return new Response(JSON.stringify({ access_token: "fresh", refresh_token: "rt2" }), { status: 200 });
      }
      const auth = (init?.headers as Record<string, string> | undefined)?.Authorization;
      return auth === "Bearer fresh" ? new Response("{}", { status: 200 }) : unauthorized();
    });
    vi.stubGlobal("fetch", fetchMock);
    const client: PrismClient = new PrismClient({
      baseUrl: "http://worker",
      getAccessToken: () => token,
      onUnauthorized: async () => {
        token = (await client.refresh("rt")).access_token;
        return token;
      },
    });

    await Promise.all([1, 2, 3, 4].map((n) => client.request("GET", `/api/v1/x/${n}`)));
    expect(refreshes).toBe(1);
  });

  it("keeps reading a worker file after its token expires, until the reader or profile leaves", async () => {
    let token = "stale";
    const file = { stream_url: "/api/v1/stream/file", media_file_id: "file", session_id: "read" };
    const fetchMock = vi.fn<typeof fetch>(async (url) =>
      String(url).endsWith("token=fresh") ? new Response("page") : unauthorized());
    vi.stubGlobal("fetch", fetchMock);
    const onUnauthorized = vi.fn(async () => {
      token = "fresh";
      return token;
    });
    const client = new PrismClient({ baseUrl: "http://worker", getAccessToken: () => token, onUnauthorized });
    const reader = new AbortController();
    const init = { signal: reader.signal, headers: { Range: "bytes=0-3" } };

    const pages = await Promise.all([client.fetchWorkerFile(file, init), client.fetchWorkerFile(file, init)]);
    expect(await Promise.all(pages.map((page) => page.text()))).toEqual(["page", "page"]);
    expect(onUnauthorized).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls.every(([, sent]) => sent === init)).toBe(true);

    fetchMock.mockClear();
    token = "stale";
    onUnauthorized.mockImplementation(async () => {
      client.invalidateProfile();
      return "fresh";
    });
    await expect(client.fetchWorkerFile(file, init)).rejects.toMatchObject({ name: "AbortError" });
    expect(fetchMock).toHaveBeenCalledTimes(1);
    reader.abort();
    await expect(client.fetchWorkerFile(file, init)).rejects.toMatchObject({ name: "AbortError" });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("does not refresh when login itself is rejected", async () => {
    const fetchMock = vi.fn().mockImplementation(async () => unauthorized());
    vi.stubGlobal("fetch", fetchMock);
    const onUnauthorized = vi.fn(async () => null);
    const client = new PrismClient({ baseUrl: "http://worker", onUnauthorized });
    await expect(
      client.login({ username: "bob", password: "nope" } as Parameters<PrismClient["login"]>[0])
    ).rejects.toMatchObject({ status: 401 });
    expect(onUnauthorized).not.toHaveBeenCalled();
  });
});
