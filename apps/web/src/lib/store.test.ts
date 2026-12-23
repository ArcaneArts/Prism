import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AuthResponse } from "@prism/api-client";

function auth(id: string, token = id): AuthResponse {
  return {
    access_token: token, refresh_token: `${token}-refresh`, expires_in_secs: 900,
    user: {
      id, username: id, display_name: id, created_at: "2026-01-01T00:00:00Z",
      is_admin: false, is_disabled: false, is_owner: false,
    },
  };
}

function heldResponse() {
  let release!: (response: Response) => void;
  const pending = new Promise<Response>((resolve) => { release = resolve; });
  return { pending, release };
}

const denied = () => new Response(null, { status: 401 });
const linked: AuthResponse = {
  ...auth("ana"),
  relay_linkage: {
    worker_id: "home", relay_url: "https://relay", key_id: "device", linkage_key: "test-linkage",
  },
};
const challenge = () => Response.json({ nonce_hex: "00112233445566778899aabbccddeeff" });
const verified = () => Response.json({ relay_session_token: "relay-token" });
const send = vi.fn<typeof fetch>();
const onLogout = vi.fn(async () => undefined);
const saved = new Map<string, string>();
const persisted = () => JSON.parse(saved.get("prism_session_v1") ?? "null");

async function signedIn() {
  const { prismClient: client, useAuthStore } = await import("./store");
  const state = useAuthStore.getState;
  state().setAuth(auth("ana"), "home");
  return { state, client };
}

describe("session ownership", () => {
  beforeEach(() => {
    vi.resetModules();
    saved.clear();
    send.mockReset();
    onLogout.mockClear();
    vi.stubGlobal("window", { location: { protocol: "http:", origin: "http://worker" }, __PRISM_PLATFORM__: { onLogout } });
    vi.stubGlobal("localStorage", { getItem: saved.get.bind(saved), setItem: saved.set.bind(saved) });
    vi.stubGlobal("fetch", send);
  });

  afterEach(() => vi.unstubAllGlobals());

  it("shares one relay handshake and keeps the device linked through a worker refresh", async () => {
    const { state, client } = await signedIn();
    state().setAuth(linked, "home");
    let challenges = 0;
    send.mockImplementation(async (url, init) => {
      if (String(url).startsWith("http://worker/")) throw new TypeError("out of range");
      if (String(url).endsWith("/_relay/challenge")) {
        challenges += 1;
        return challenge();
      }
      if (String(url).endsWith("/_relay/auth")) return verified();
      const headers = new Headers(init?.headers);
      expect(headers.get("X-Prism-Relay-Token")).toBe("relay-token");
      if (String(url).endsWith("/auth/refresh")) return Response.json(auth("ana", "fresh"));
      return headers.get("Authorization") === "Bearer fresh" ? Response.json(linked.user) : denied();
    });
    expect(await Promise.all([client.me(), client.me()])).toEqual([linked.user, linked.user]);
    expect(challenges).toBe(1);
    expect(client.baseUrl).toBe("https://relay");
    expect(state().accessToken).toBe("fresh");
    expect([...saved.values()].join("")).not.toMatch(/test-linkage|relay-token/);
    state().clearAuth();
    expect(client.baseUrl).toBe("http://worker");
    await expect(client.getInfo()).rejects.toThrow("out of range");
    expect(challenges).toBe(1);
  });

  it("restores a mobile relay key only for the linked worker, account and sign-in", async () => {
    const secrets = new Map<string, string>();
    vi.stubGlobal("window", { location: window.location, __PRISM_PLATFORM__: {
      runtime: "mobile", onLogout,
      setSecret: async (name: string, key: string) => { secrets.set(name, key); },
      getSecret: async (name: string) => secrets.get(name) ?? null,
      deleteSecret: async (name: string) => { secrets.delete(name); },
    } });
    const { state } = await signedIn();
    state().setAuth(linked, "home");
    state().setUser({ ...linked.user, display_name: "Reader" });
    const original = persisted();
    await vi.waitFor(() => expect(secrets.size).toBe(1));
    expect(JSON.stringify(original)).not.toMatch(/test-linkage|relay-token/);
    send.mockImplementation(async url => {
      if (String(url).startsWith("http://worker/")) throw new TypeError("offline");
      if (String(url).endsWith("/_relay/challenge")) return challenge();
      if (String(url).endsWith("/_relay/auth")) return verified();
      return Response.json(linked.user);
    });
    for (const change of [{ workerId: "away" }, { user: auth("bo").user },
                          { relay: { ...original.relay, keyId: "different" } }]) {
      saved.set("prism_session_v1", JSON.stringify({ ...original, ...change }));
      vi.resetModules();
      const { prismClient } = await import("./store");
      await expect(prismClient.me()).rejects.toThrow("Sign in directly");
    }
    expect(send).toHaveBeenCalledTimes(3);
    saved.set("prism_session_v1", JSON.stringify(original));
    vi.resetModules();
    const { prismClient, useAuthStore } = await import("./store");
    expect(await prismClient.me()).toEqual(linked.user);
    expect(prismClient.isUsingRelay).toBe(true);
    useAuthStore.getState().clearAuth();
    await vi.waitFor(() => expect(secrets.size).toBe(0));
    expect(persisted().relay).toBeUndefined();
  });

  it("removes a mobile key that finishes saving after the account changed", async () => {
    const write = heldResponse();
    const setSecret = vi.fn(async (_name: string, _key: string) => { await write.pending; });
    const deleteSecret = vi.fn(async () => {});
    vi.stubGlobal("window", { location: window.location, __PRISM_PLATFORM__: {
      runtime: "mobile", onLogout, setSecret, deleteSecret,
    } });
    const { state } = await signedIn();
    state().setAuth(linked, "home");
    await vi.waitFor(() => expect(setSecret).toHaveBeenCalledOnce());
    state().setAuth(auth("bo"), "home");
    expect(deleteSecret).not.toHaveBeenCalled();
    write.release(new Response());
    await vi.waitFor(() => expect(deleteSecret).toHaveBeenCalledWith(setSecret.mock.calls[0]?.[0]));
    expect(persisted().user.id).toBe("bo");
    expect(persisted().relay).toBeUndefined();
  });

  it("keeps an in-memory link when storage fails and still tries direct requests on reload", async () => {
    const unavailable = vi.fn(async () => { throw new Error("keychain unavailable"); });
    vi.stubGlobal("window", { location: window.location, __PRISM_PLATFORM__: {
      runtime: "mobile", onLogout, setSecret: unavailable, getSecret: unavailable,
    } });
    const { state, client } = await signedIn();
    state().setAuth(linked, "home");
    send.mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValueOnce(challenge()).mockResolvedValueOnce(verified())
      .mockResolvedValueOnce(Response.json(linked.user));
    expect(await client.me()).toEqual(linked.user);
    expect(unavailable).toHaveBeenCalledOnce();
    vi.resetModules();
    const { prismClient } = await import("./store");
    send.mockResolvedValueOnce(Response.json(linked.user)).mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValueOnce(Response.json(linked.user));
    expect(await prismClient.me()).toEqual(linked.user);
    expect(unavailable).toHaveBeenCalledOnce();
    await expect(prismClient.me()).rejects.toThrow("Sign in directly");
    expect(unavailable).toHaveBeenCalledTimes(2);
    expect(await prismClient.me()).toEqual(linked.user);
    expect(send.mock.calls.slice(-3).map(([url]) => url)).toEqual(Array(3).fill("http://worker/api/v1/auth/me"));
    expect(onLogout).not.toHaveBeenCalled();
  });

  it("does not resend a rotating refresh through the relay after a lost direct reply", async () => {
    const { state, client } = await signedIn();
    state().setAuth(linked, "home");
    send.mockResolvedValueOnce(denied()).mockRejectedValueOnce(new TypeError("connection reset"));
    await expect(client.me()).rejects.toMatchObject({ status: 401 });
    expect(send.mock.calls.map(([url]) => url)).toEqual([
      "http://worker/api/v1/auth/me", "http://worker/api/v1/auth/refresh",
    ]);
    expect(onLogout).not.toHaveBeenCalled();
    expect(state().user?.id).toBe("ana");
  });

  it("recovers direct access after a relay rejection without wiping offline media", async () => {
    const { state, client } = await signedIn();
    state().setAuth(linked, "home");
    send.mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValueOnce(challenge()).mockResolvedValueOnce(verified()).mockResolvedValueOnce(denied())
      .mockResolvedValueOnce(new Response(null, { status: 403, headers: { "X-Prism-Relay-Auth": "required" } }))
      .mockResolvedValueOnce(challenge()).mockResolvedValueOnce(new Response(null, { status: 403 }))
      .mockResolvedValueOnce(Response.json(linked.user));
    await expect(client.me()).rejects.toMatchObject({ status: 401 });
    expect(onLogout).not.toHaveBeenCalled();
    expect(state().refreshToken).toBe("ana-refresh");
    expect(await client.me()).toEqual(linked.user);
    expect(send.mock.calls.at(-1)?.[0]).toBe("http://worker/api/v1/auth/me");
  });

  it("discards a late relay handshake when another user signs in", async () => {
    const { state, client } = await signedIn();
    state().setAuth(linked, "home");
    const held = heldResponse();
    send.mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValueOnce(challenge()).mockReturnValueOnce(held.pending)
      .mockResolvedValueOnce(Response.json(auth("bo").user));
    const request = client.me();
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(3));
    state().setAuth(auth("bo"), "home");
    held.release(verified());
    await expect(request).rejects.toMatchObject({ name: "AbortError" });
    expect(await client.me()).toEqual(auth("bo").user);
    expect(send.mock.calls[3]?.[0]).toBe("http://worker/api/v1/auth/me");
    expect(new Headers(send.mock.calls[3]?.[1]?.headers).has("X-Prism-Relay-Token")).toBe(false);
  });

  it.each(["logout", "replacement", "server"])("retires private queries and playback on %s", async (change) => {
    const { state } = await signedIn();
    const { useSessionView } = await import("./sessionView");
    const { useAudioStore } = await import("./audioStore");
    const { useDetailStore } = await import("./detailStore");
    const previous = useSessionView.getState();
    const pending = heldResponse();
    const fetchPrivate = vi.fn(() => pending.pending);
    const request = previous.queries.fetchQuery({ queryKey: ["private"], queryFn: fetchPrivate, retry: 2 });
    const cancelled = expect(request).rejects.toThrow();
    previous.queries.setQueryData(["menu"], "first reader");
    useAudioStore.setState({ lyricsLrc: "private lyrics", expanded: true, shuffle: true });
    useDetailStore.setState({ stack: [{ kind: "me" }], rootScrollY: 500 });

    if (change === "replacement") state().setAuth(auth("ana", "another-session"));
    else if (change === "server") state().setServerUrl("https://another.worker");
    else state().clearAuth();

    pending.release(Response.json({}));
    await cancelled;
    const current = useSessionView.getState();
    expect(current.queries).not.toBe(previous.queries);
    expect(previous.queries.getQueryCache().getAll()).toHaveLength(0);
    previous.queries.setQueryData(["menu"], "late result");
    expect(current.queries.getQueryData(["menu"])).toBeUndefined();
    expect(fetchPrivate).toHaveBeenCalledOnce();
    expect(useAudioStore.getState()).toEqual(useAudioStore.getInitialState());
    expect(useDetailStore.getState()).toEqual(useDetailStore.getInitialState());
  });

  it("retires the profile in sibling tabs of this login only, including after a refresh", async () => {
    const { state, client } = await signedIn();
    const { listenForProfileSwitches, notifyProfileSwitch, useSessionView } = await import("./sessionView");
    const events = new EventTarget();
    vi.stubGlobal("window", Object.assign(events, window));
    const write = vi.fn(saved.set.bind(saved));
    vi.stubGlobal("localStorage", { getItem: saved.get.bind(saved), setItem: write, removeItem: saved.delete.bind(saved) });
    const stop = listenForProfileSwitches();
    const first = useSessionView.getState();
    const signal = client.profileSignal;
    notifyProfileSwitch();
    const [key, newValue] = write.mock.calls[0]!;
    expect(newValue).toBe(persisted().loginId);
    expect(saved.has(key)).toBe(false);
    expect(signal.aborted).toBe(false);
    const receive = () => events.dispatchEvent(Object.assign(new Event("storage"), { key, newValue }));

    const refreshed = auth("ana", "refreshed");
    send.mockResolvedValueOnce(denied()).mockResolvedValueOnce(Response.json(refreshed))
      .mockResolvedValueOnce(Response.json(refreshed.user));
    await client.me();
    state().setUser({ ...refreshed.user, display_name: "Reader" });
    expect(persisted().loginId).toBe(newValue);
    receive();
    expect(signal.aborted).toBe(true);
    expect(first.session.aborted).toBe(false);
    expect(useSessionView.getState().queries).not.toBe(first.queries);
    expect(state().accessToken).toBe("refreshed");
    stop();
    const next = client.profileSignal;
    receive();
    expect(next.aborted).toBe(false);

    const unlisten = listenForProfileSwitches();
    state().setAuth(auth("ana", "another-login"));
    const separate = client.profileSignal;
    receive();
    expect(separate.aborted).toBe(false);
    unlisten();
  });

  it("keeps the mounted view through a refresh and account edits", async () => {
    const { state, client } = await signedIn();
    const { useSessionView } = await import("./sessionView");
    const previous = useSessionView.getState();
    const rotated = auth("ana", "rotated");
    send.mockResolvedValueOnce(denied()).mockResolvedValueOnce(Response.json(rotated))
      .mockResolvedValueOnce(Response.json(rotated.user));
    await client.me();
    expect(state().accessToken).toBe("rotated");
    state().setUser({ ...rotated.user, display_name: "Ana" });
    expect(useSessionView.getState()).toBe(previous);
  });

  it.each(["sign out", "another login", "failed refresh"])("ignores an old refresh after %s", async (scenario) => {
    const { state, client } = await signedIn();
    const refresh = heldResponse();
    send.mockResolvedValueOnce(denied()).mockReturnValueOnce(refresh.pending).mockResolvedValueOnce(Response.json({}));
    const request = client.me().catch(() => null);
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    state().clearAuth();
    if (scenario !== "sign out") state().setAuth(auth("bo"));
    refresh.release(scenario === "failed refresh" ? denied() : Response.json(auth("ana", "rotated")));
    await request;
    const expected = scenario === "sign out" ? null : "bo";
    expect(state().accessToken).toBe(expected);
    expect(persisted().accessToken).toBe(expected);
    expect(onLogout).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenCalledTimes(2);
  });

  it("lets a replacement login refresh while the old refresh is unresolved", async () => {
    const { state, client } = await signedIn();
    const old = heldResponse();
    const current = heldResponse();
    const fresh = auth("bo", "fresh");
    const refreshes: string[] = [];
    send.mockImplementation(async (url, init) => {
      if (String(url).endsWith("/auth/refresh")) {
        const token = JSON.parse(String(init?.body)).refresh_token;
        refreshes.push(token);
        return token === "ana-refresh" ? old.pending : current.pending;
      }
      return new Headers(init?.headers).get("Authorization") === "Bearer fresh" ? Response.json(fresh.user) : denied();
    });
    const first = client.me().catch(() => null);
    await vi.waitFor(() => expect(refreshes).toHaveLength(1));
    state().setAuth(auth("bo"));
    const second = client.me().catch(() => null);
    await vi.waitFor(() => expect(refreshes).toHaveLength(2));
    old.release(denied());
    await first;
    const third = client.me().catch(() => null);
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(5));
    current.release(Response.json(fresh));
    expect(await Promise.all([second, third])).toEqual([fresh.user, fresh.user]);
    expect(refreshes).toEqual(["ana-refresh", "bo-refresh"]);
    expect(onLogout).not.toHaveBeenCalled();
  });

  it("does not clear a new login when the previous sign-out finishes", async () => {
    const { state, client } = await signedIn();
    const previous = client.profileSignal;
    const logout = heldResponse();
    send.mockReturnValueOnce(logout.pending);
    const pending = state().signOut();
    expect(previous.aborted).toBe(true);
    state().setAuth(auth("bo"));
    logout.release(new Response(null, { status: 204 }));
    await pending;
    expect(state().user?.id).toBe("bo");
    expect(onLogout).not.toHaveBeenCalled();
  });

  it.each(["write", "artifact", "chunk", "resume", "finish"] as const)("never replays a late %s under a new login", async (kind) => {
    const { state, client } = await signedIn();
    const first = heldResponse();
    send.mockReturnValueOnce(first.pending).mockResolvedValueOnce(Response.json(auth("bo", "fresh")));
    const operations = {
      write: () => client.request("POST", "/api/v1/private", { name: "ana" }),
      artifact: () => client.requestText("/api/v1/artifacts/item"),
      finish: () => client.completeUpload("job", { parts: [] }),
      chunk: () => client.patchUploadChunk("job", 0, new Uint8Array([42])),
      resume: () => client.patchUploadChunk("job", 0, new Uint8Array([42]), { resume: true }),
    };
    const request = operations[kind]();
    state().setAuth(auth("bo"));
    first.release(kind === "finish" ? new Response(null, { status: 502 }) : kind === "resume"
      ? new Response(null, { status: 204, headers: { "Upload-Offset": "0" } }) : denied());
    await expect(request).rejects.toMatchObject({ name: "AbortError" });
    expect(send).toHaveBeenCalledTimes(1);
    expect(state().accessToken).toBe("bo");
  });

  it("changes workers without forwarding credentials or accepting a delayed login", async () => {
    const { state, client } = await signedIn();
    const first = heldResponse();
    send.mockReturnValueOnce(first.pending).mockResolvedValueOnce(Response.json({}));
    const login = client.login({ username: "ana", password: "fixture", device_id: "phone", device_name: "Phone", platform: "web" });
    state().setServerUrl("http://other/");
    await client.getInfo();
    first.release(Response.json(auth("ana")));
    await expect(login).rejects.toMatchObject({ name: "AbortError" });
    expect(new Headers(send.mock.calls[1]?.[1]?.headers).has("Authorization")).toBe(false);
    expect(persisted()).toEqual({ serverUrl: "http://other", accessToken: null, refreshToken: null, workerId: null, user: null });
  });

  it("keeps offline copies on transport errors but wipes them on rejected refresh", async () => {
    const { state, client } = await signedIn();
    send.mockResolvedValueOnce(denied()).mockRejectedValueOnce(new TypeError("offline"))
      .mockResolvedValueOnce(denied()).mockResolvedValueOnce(denied());
    await expect(client.me()).rejects.toBeDefined();
    expect(state().refreshToken).toBe("ana-refresh");
    expect(onLogout).not.toHaveBeenCalled();
    await expect(client.me()).rejects.toBeDefined();
    expect(state().user).toBeNull();
    expect(onLogout).toHaveBeenCalledTimes(1);
  });

  it("accepts rotated credentials across a profile change without replaying old writes", async () => {
    const { state, client } = await signedIn();
    const refresh = heldResponse();
    send.mockResolvedValueOnce(denied()).mockReturnValueOnce(refresh.pending)
      .mockResolvedValueOnce(Response.json({ active_profile_id: "kids", profiles: [] }));
    const write = client.request("POST", "/api/v1/private").catch(() => null);
    await vi.waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    await client.selectProfile({ profile_id: "kids" });
    refresh.release(Response.json(auth("ana", "fresh")));
    await write;
    expect(state().accessToken).toBe("fresh");
    expect(send).toHaveBeenCalledTimes(3);
  });

  it("uses an already rotated token for a delayed 401 on the same login", async () => {
    const { client } = await signedIn();
    const slow = heldResponse();
    const fresh = auth("ana", "fresh");
    send.mockReturnValueOnce(slow.pending).mockResolvedValueOnce(denied()).mockResolvedValueOnce(Response.json(fresh))
      .mockResolvedValueOnce(Response.json(fresh.user)).mockResolvedValueOnce(Response.json(fresh.user));
    const first = client.me();
    await client.me();
    slow.release(denied());
    await expect(first).resolves.toEqual(fresh.user);
    expect(send.mock.calls.filter(([url]) => String(url).endsWith("/auth/refresh"))).toHaveLength(1);
  });
});
