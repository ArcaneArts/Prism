import { assert, describe, expect, it, vi } from "vitest";
import type { S3DecryptionParamsDto } from "@prism/api-client";
import {
  carLinkKey,
  createMobilePlatformAdapter,
  dispatchRemoteCommand,
  wireRemoteCommands,
  type RemoteCommandTarget,
} from "./adapter";
import type { PrismNativePlugin } from "./definitions";

type Call = { method: string; args: unknown };

function recordingPlugin(): {
  plugin: PrismNativePlugin;
  calls: Call[];
  secrets: Map<string, string>;
  routeListeners: ((e: unknown) => void)[];
} {
  const calls: Call[] = [];
  const secrets = new Map<string, string>();
  const routeListeners: ((e: unknown) => void)[] = [];
  const record = (method: string, args?: unknown) => calls.push({ method, args });
  const plugin = {
    async startLoopback() {
      record("startLoopback");
      return { port: 41234 };
    },
    async registerEncryptedStream(args: { presignedUrl: string; contentType: string }) {
      record("registerEncryptedStream", args);
      return { url: `http://127.0.0.1:41234/stream/tok-${calls.length}` };
    },
    async unregisterEncryptedStream(args: { url: string }) {
      record("unregisterEncryptedStream", args);
    },
    async downloadOfflineDecrypted(args: unknown) {
      record("downloadOfflineDecrypted", args);
      return { path: "/vault/abc.bin", sizeBytes: 10 };
    },
    async removeOfflineCopy(args: unknown) {
      record("removeOfflineCopy", args);
    },
    async secureGet({ key }: { key: string }) {
      record("secureGet", key);
      return { value: secrets.get(key) ?? null };
    },
    async secureSet({ key, value }: { key: string; value: string }) {
      record("secureSet", key);
      secrets.set(key, value);
    },
    async secureDelete({ key }: { key: string }) {
      record("secureDelete", key);
      secrets.delete(key);
    },
    async clearProfilePins() {
      record("clearProfilePins");
    },
    async secureClear() {
      record("secureClear");
      secrets.clear();
    },
    async updateNowPlaying(args: unknown) {
      record("updateNowPlaying", args);
    },
    async clearNowPlaying() {
      record("clearNowPlaying");
    },
    async setCarSession(args: unknown) {
      record("setCarSession", args);
    },
    async clearCarSession() {
      record("clearCarSession");
    },
    async wipeOfflineVault() {
      record("wipeOfflineVault");
      return { removedFiles: 2 };
    },
    async clearUploads() {
      record("clearUploads");
    },
    async showRoutePicker() {
      record("showRoutePicker");
    },
    async configureOfflineSync(args: unknown) {
      record("configureOfflineSync", args);
      return { enabled: true, wifiOnly: true, chargingOnly: false, deviceId: "dev-1", held: [], last: null };
    },
    async getOfflineSyncStatus() {
      record("getOfflineSyncStatus");
      return { enabled: false, wifiOnly: true, chargingOnly: false, deviceId: null, held: [], last: null };
    },
    async runOfflineSync() {
      record("runOfflineSync");
      routeListeners.at(-1)?.({ title: "Episode 1", index: 0, total: 2 });
      return { downloaded: ["m1"], removed: [], failed: [], heldFiles: 1, heldBytes: 10, retry: false };
    },
    async getAudioRoute() {
      record("getAudioRoute");
      return { name: "Living Room", airplay: true, external: true };
    },
    async addListener(event: string, fn: (e: unknown) => void) {
      record("addListener", event);
      routeListeners.push(fn);
      return {
        remove: async () => {
          record("removeListener", event);
        },
      };
    },
  } as unknown as PrismNativePlugin;
  return { plugin, calls, secrets, routeListeners };
}

const decryption: S3DecryptionParamsDto = {
  chunk_size_bytes: 65536,
  cipher_suite: "aes256_gcm_v1",
  ciphertext_size_bytes: 1104,
  file_key_b64: "AAAA",
  file_salt_b64: "BBBB",
  plaintext_size_bytes: 1024,
  source_object_id: "00000000-0000-0000-0000-000000000001",
};

describe("createMobilePlatformAdapter", () => {
  it("offers the AirPlay route picker and audio route on iOS only", async () => {
    const android = createMobilePlatformAdapter(recordingPlugin().plugin, { os: "android" });
    expect(android.showAudioRoutePicker).toBeUndefined();
    expect(android.onAudioRouteChange).toBeUndefined();

    const { plugin, calls, routeListeners } = recordingPlugin();
    const ios = createMobilePlatformAdapter(plugin, { os: "ios" });
    await ios.showAudioRoutePicker!();
    expect(await ios.getAudioRoute!()).toEqual({ name: "Living Room", airplay: true, external: true });
    const seen: unknown[] = [];
    const off = ios.onAudioRouteChange!((r) => seen.push(r));
    await Promise.resolve();
    routeListeners[0]!({ name: "This device", airplay: false, external: false });
    expect(seen).toEqual([{ name: "This device", airplay: false, external: false }]);
    off();
    await new Promise((r) => setTimeout(r, 0));
    expect(calls.map((c) => c.method)).toEqual([
      "showRoutePicker",
      "getAudioRoute",
      "addListener",
      "removeListener",
    ]);
  });

  it("bridges native offline sync and drops the progress listener afterwards", async () => {
    const { plugin, calls } = recordingPlugin();
    const sync = createMobilePlatformAdapter(plugin).offlineSync!;
    const manifest = [{ mediaFileId: "m0", sourceObjectId: "o0", bytes: 5 }];
    const status = await sync.configure({ deviceId: "dev-1", enabled: true, wifiOnly: true, chargingOnly: false, manifest });
    expect(status.deviceId).toBe("dev-1");
    expect(calls[0]).toEqual({
      method: "configureOfflineSync",
      args: { deviceId: "dev-1", enabled: true, wifiOnly: true, chargingOnly: false, manifest },
    });
    const progress: unknown[] = [];
    const report = await sync.runNow((p) => progress.push(p));
    expect(report.downloaded).toEqual(["m1"]);
    expect(progress).toEqual([{ title: "Episode 1", index: 0, total: 2 }]);
    await new Promise((r) => setTimeout(r, 0));
    expect(calls.map((c) => c.method).slice(1)).toEqual(["addListener", "runOfflineSync", "removeListener"]);
    expect((await sync.status()).enabled).toBe(false);
  });

  it("uses only the biometric bridge for profile PINs, including after a cancelled prompt", async () => {
    const { plugin, calls, secrets } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    const key = "login/profile";
    const pins = adapter.profilePins!;
    plugin.profilePinStatus = vi.fn(async () => ({ available: true, saved: false }));
    plugin.saveProfilePin = vi.fn(async () => {});
    plugin.readProfilePin = vi.fn(async () => ({ pin: "4831" })).mockRejectedValueOnce(new Error("cancelled"));
    plugin.forgetProfilePin = vi.fn(async () => {});

    expect(await pins.status(key)).toEqual({ available: true, saved: false });
    expect(plugin.profilePinStatus).toHaveBeenCalledWith({ key });
    await pins.save(key, "4831");
    expect(plugin.saveProfilePin).toHaveBeenCalledWith({ key, pin: "4831" });
    await expect(pins.read(key)).rejects.toThrow("cancelled");
    expect(await pins.read(key)).toBe("4831");
    expect(plugin.readProfilePin).toHaveBeenCalledTimes(2);
    expect(plugin.readProfilePin).toHaveBeenCalledWith({ key });
    await pins.forget(key);
    expect(plugin.forgetProfilePin).toHaveBeenCalledWith({ key });
    expect(calls).toEqual([]);
    expect(secrets.size).toBe(0);
  });

  it("reports the mobile runtime and namespaces secure storage keys", async () => {
    const { plugin, secrets } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    expect(adapter.runtime).toBe("mobile");
    await adapter.setSecret("refresh_token", "r1");
    expect(secrets.get("prism.refresh_token")).toBe("r1");
    expect(await adapter.getSecret("refresh_token")).toBe("r1");
    await adapter.deleteSecret("refresh_token");
    expect(await adapter.getSecret("refresh_token")).toBeNull();
  });

  it("starts the loopback decryptor once and registers each encrypted stream", async () => {
    const { plugin, calls } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    const first = new AbortController();
    const second = new AbortController();
    const a = await adapter.resolveEncryptedStreamUrl!("https://s3/a", decryption, "audio/flac", first.signal);
    const b = await adapter.resolveEncryptedStreamUrl!("https://s3/b", decryption, undefined, second.signal);
    expect(a).toMatch(/^http:\/\/127\.0\.0\.1:41234\/stream\//);
    expect(a).not.toBe(b);
    expect(calls.filter((c) => c.method === "startLoopback")).toHaveLength(1);
    const regs = calls.filter((c) => c.method === "registerEncryptedStream");
    expect(regs.map((r) => (r.args as { contentType: string }).contentType)).toEqual([
      "audio/flac",
      "application/octet-stream",
    ]);
    const closed = () => calls.filter((c) => c.method === "unregisterEncryptedStream").map((c) => c.args);
    first.abort();
    expect(closed()).toEqual([{ url: a }]);
    second.abort();
    expect(closed()).toEqual([{ url: a }, { url: b }]);
  });

  it("releases a registration delivered after the reader was closed", async () => {
    const { plugin, calls } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    const reader = new AbortController();
    plugin.registerEncryptedStream = async () => {
      reader.abort();
      return { url: "http://127.0.0.1:41234/stream/late" };
    };
    await expect(adapter.resolveEncryptedStreamUrl!("https://s3/book", decryption, "application/pdf", reader.signal))
      .rejects.toMatchObject({ name: "AbortError" });
    expect(calls.at(-1)).toEqual({
      method: "unregisterEncryptedStream", args: { url: "http://127.0.0.1:41234/stream/late" },
    });
  });

  it("releases the original and renewed streams once when the page closes", async () => {
    const { plugin, calls } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    const page = new EventTarget();
    const playback = new AbortController();
    vi.stubGlobal("window", page);
    try {
      const urls = await Promise.all(["old", "new"].map((name) =>
        adapter.resolveEncryptedStreamUrl!(`https://s3/${name}`, decryption, "video/mp4", playback.signal)));
      page.dispatchEvent(new Event("pagehide"));
      playback.abort();
      expect(calls.filter((call) => call.method === "unregisterEncryptedStream").map((call) => call.args))
        .toEqual(urls.map((url) => ({ url })));
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("forwards Now Playing extras for spoken-word content", async () => {
    const { plugin, calls } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    await adapter.updateNowPlaying!("Chapter 3", "Narrator", true, {
      durationMs: 3_600_000,
      positionMs: 120_000,
      playbackRate: 1.5,
      spokenWord: true,
    });
    expect(calls.at(-1)).toEqual({
      method: "updateNowPlaying",
      args: {
        title: "Chapter 3",
        artist: "Narrator",
        playing: true,
        album: null,
        artworkUrl: null,
        durationMs: 3_600_000,
        positionMs: 120_000,
        playbackRate: 1.5,
        spokenWord: true,
        video: false,
      },
    });
    await adapter.updateNowPlaying!("The film", null, false, { video: true, positionMs: 7300 });
    expect(calls.at(-1)?.args).toMatchObject({ video: true, spokenWord: false, playing: false, positionMs: 7300 });
    await adapter.clearNowPlaying?.();
    expect(calls.at(-1)?.method).toBe("clearNowPlaying");
  });

  it("wipes the vault, lock-screen state, car session and secure storage on logout", async () => {
    const { plugin, calls, secrets } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    await adapter.setSecret("access_token", "a");
    await adapter.onLogout!();
    expect(calls.map((c) => c.method).slice(-6)).toEqual([
      "clearNowPlaying",
      "clearCarSession",
      "wipeOfflineVault",
      "clearProfilePins",
      "secureClear",
      "clearUploads",
    ]);
    expect(secrets.size).toBe(0);
  });

  it("keeps secure storage while other logins need it", async () => {
    const { plugin, calls, secrets } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    await adapter.setSecret("relay", "key");
    await adapter.onLogout!({ keepSecrets: true });
    expect(calls.map((c) => c.method).slice(-3)).toEqual(["clearCarSession", "wipeOfflineVault", "clearProfilePins"]);
    expect(secrets.size).toBe(1);
  });

  it("still wipes secrets and downloads when the audio and car services fail", async () => {
    const { plugin, calls, secrets } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    await adapter.setSecret("pin", "fixture");
    plugin.clearNowPlaying = async () => { throw new Error("audio unavailable"); };
    plugin.clearCarSession = async () => { throw new Error("car unavailable"); };
    await expect(adapter.onLogout!()).rejects.toThrow();
    expect(calls.map((call) => call.method)).toContain("wipeOfflineVault");
    expect(secrets.size).toBe(0);
  });

  it("hands a file to the app under the session that will send it", async () => {
    const { plugin } = recordingPlugin();
    let linkKey: string | null = "http://worker|ana|main";
    const prepared = vi.fn(async (_upload: unknown) => ({ url: "http://127.0.0.1:41234/upload/tok" }));
    Object.assign(plugin, {
      getCarLink: async () => ({ linkKey }), prepareUpload: prepared,
      listUploads: async () => ({ uploads: [{ uploadId: "a", linkKey }, { uploadId: "b", linkKey: "http://worker|bo|main" }] }),
    });
    const put = vi.fn<typeof fetch>(async () => new Response(null, { status: 204 }));
    vi.stubGlobal("fetch", put);
    const { uploads } = createMobilePlatformAdapter(plugin);
    const owner = { baseUrl: "http://worker", userId: "ana" };
    const file = new Blob(["film"]);
    const upload = { uploadId: "a", name: "Film.mkv", partBytes: 5, directS3: true, encryption: null };
    await uploads!.send(owner, file, upload);
    expect(prepared).toHaveBeenCalledExactlyOnceWith({
      uploadId: "a", name: "Film.mkv", partBytes: 5, directS3: true, linkKey, baseUrl: "http://worker", sizeBytes: 4,
    });
    expect(put).toHaveBeenCalledExactlyOnceWith("http://127.0.0.1:41234/upload/tok", { method: "PUT", body: file });
    expect((await uploads!.list(owner)).map(({ uploadId }) => uploadId)).toEqual(["a"]);
    put.mockResolvedValueOnce(new Response("couldn't keep the file", { status: 507 }));
    await expect(uploads!.send(owner, file, upload)).rejects.toThrow("couldn't keep the file");
    linkKey = null;
    await expect(uploads!.send(owner, file, upload)).rejects.toThrow("isn't signed in");
    vi.unstubAllGlobals();
  });

  it("removes a single decrypted offline copy by source object id", async () => {
    const { plugin, calls } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    await adapter.removeOfflineCopy!("00000000-0000-0000-0000-000000000001");
    expect(calls.at(-1)).toEqual({
      method: "removeOfflineCopy",
      args: { sourceObjectId: "00000000-0000-0000-0000-000000000001" },
    });
  });
});

describe("dispatchRemoteCommand", () => {
  function target(): { t: RemoteCommandTarget; log: string[] } {
    const log: string[] = [];
    return {
      log,
      t: {
        play: () => log.push("play"),
        pause: () => log.push("pause"),
        toggle: () => log.push("toggle"),
        next: () => log.push("next"),
        previous: () => log.push("previous"),
        seekBy: (d) => log.push(`seekBy:${d}`),
        seekTo: (p) => log.push(`seekTo:${p}`),
        stop: () => log.push("stop"),
      },
    };
  }

  it("ignores queued audio commands immediately when Watch takes over", async () => {
    const { plugin, routeListeners, calls } = recordingPlugin();
    const { t: controls, log } = target();
    const release = wireRemoteCommands(plugin, controls, new AbortController().signal);
    const [send] = routeListeners;
    assert.isDefined(send);
    send({ action: "play" });
    release();
    send({ action: "next" });
    send({ action: "play" });
    expect(log).toEqual(["play"]);
    await vi.waitFor(() => expect(calls.at(-1)).toEqual({ method: "removeListener", args: "remoteCommand" }));
  });

  it("rejects commands from the previous profile before the player rerenders", () => {
    const { plugin, routeListeners } = recordingPlugin();
    const { t: controls, log } = target();
    const profile = new AbortController();
    const release = wireRemoteCommands(plugin, controls, profile.signal);
    const [send] = routeListeners;
    assert.isDefined(send);
    send({ action: "pause" });
    profile.abort();
    send({ action: "play" });
    expect(log).toEqual(["pause"]);
    release();
  });

  it("maps 15s/30s skips and absolute seeks", () => {
    const { t, log } = target();
    dispatchRemoteCommand(t, { action: "skipForward", intervalSeconds: 30 });
    dispatchRemoteCommand(t, { action: "skipBackward", intervalSeconds: 15 });
    dispatchRemoteCommand(t, { action: "skipForward" });
    dispatchRemoteCommand(t, { action: "seek", positionMs: -50 });
    dispatchRemoteCommand(t, { action: "seek" });
    dispatchRemoteCommand(t, { action: "toggle" });
    dispatchRemoteCommand(t, { action: "next" });
    expect(log).toEqual(["seekBy:30000", "seekBy:-15000", "seekBy:30000", "seekTo:0", "toggle", "next"]);
  });

  it("hands a car queue to the player, clamping the start, and ignores empty ones", () => {
    const { t, log } = target();
    const played: Array<[string[], number]> = [];
    t.playItems = (items, start) => played.push([items.map((i) => i.id), start]);
    const items = [
      { id: "a", title: "Orbit A", itemKind: "track" },
      { id: "b", title: "Orbit B", itemKind: "track", startPositionMs: 60_000 },
    ];
    dispatchRemoteCommand(t, { action: "playItems", items, startIndex: 1 });
    dispatchRemoteCommand(t, { action: "playItems", items, startIndex: 9 });
    dispatchRemoteCommand(t, { action: "playItems", items: [] });
    dispatchRemoteCommand(t, { action: "playItems" });
    expect(played).toEqual([
      [["a", "b"], 1],
      [["a", "b"], 1],
    ]);
    expect(log).toEqual([]);
  });
});

describe("syncCarSession", () => {
  it("sets the session while signed in and clears it after", async () => {
    const { plugin, calls } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    await adapter.syncCarSession({ baseUrl: "http://192.168.1.4:8420", accessToken: "tok", deviceId: "phone-1" });
    await adapter.syncCarSession(null);
    expect(calls).toEqual([
      { method: "setCarSession", args: { baseUrl: "http://192.168.1.4:8420", accessToken: "tok", deviceId: "phone-1" } },
      { method: "clearCarSession", args: undefined },
    ]);
  });
});

describe("linkCarAccount", () => {
  const who = { baseUrl: "http://192.168.1.4:8420/", userId: "u1", profileId: null, deviceId: "phone-1" };
  const auth = { access_token: "a", refresh_token: "r", expires_in_secs: 900 };

  function setup() {
    const { plugin, calls } = recordingPlugin();
    const controller = new AbortController();
    const mint = vi.fn(async () => auth);
    const revoke = vi.fn(async (_token: string) => {});
    const save = vi.fn<PrismNativePlugin["setCarCredentials"]>().mockResolvedValue(undefined);
    plugin.getCarLink = async () => ({ linkKey: null });
    plugin.setCarCredentials = save;
    const adapter = createMobilePlatformAdapter(plugin);
    return { plugin, calls, adapter, controller, save, link: { ...who, mint, revoke, signal: controller.signal } };
  }

  function pause() {
    let release!: () => void;
    const pending = new Promise<void>((resolve) => { release = resolve; });
    return { pending, release };
  }

  it("mints and stores a car session when none matches, and leaves a matching one alone", async () => {
    let stored: string | null = null;
    const calls: unknown[] = [];
    const { adapter, plugin, link } = setup();
    plugin.getCarLink = async () => ({ linkKey: stored });
    plugin.setCarCredentials = async (opts) => {
      calls.push(opts);
      stored = opts.linkKey;
    };
    expect(await adapter.linkCarAccount(link)).toBe(true);
    expect(calls).toEqual([
      { baseUrl: who.baseUrl, refreshToken: "r", accessToken: "a", expiresInSecs: 900, deviceId: "phone-1", linkKey: "http://192.168.1.4:8420|u1|main" },
    ]);
    expect(await adapter.linkCarAccount(link)).toBe(false);
    expect(link.mint).toHaveBeenCalledTimes(1);

    // A Kids profile gets its own car session.
    expect(await adapter.linkCarAccount({ ...link, profileId: "kid" })).toBe(true);
    expect(stored).toBe("http://192.168.1.4:8420|u1|kid");
    expect(link.mint).toHaveBeenCalledTimes(2);
  });

  it("does not mint with a different login after a slow native lookup", async () => {
    const { adapter, controller, plugin, link } = setup();
    const lookup = pause();
    plugin.getCarLink = vi.fn(async () => {
      await lookup.pending;
      return { linkKey: null };
    });
    const result = adapter.linkCarAccount(link);
    await vi.waitFor(() => expect(plugin.getCarLink).toHaveBeenCalledOnce());
    controller.abort();
    await adapter.onLogout();
    lookup.release();
    await expect(result).rejects.toMatchObject({ name: "AbortError" });
    expect(link.mint).not.toHaveBeenCalled();
  });

  it("lets logout finish before a late mint and revokes only the unused token", async () => {
    const { adapter, controller, save, link } = setup();
    const response = pause();
    link.mint.mockImplementationOnce(async () => { await response.pending; return auth; });
    const result = adapter.linkCarAccount(link);
    await vi.waitFor(() => expect(link.mint).toHaveBeenCalledOnce());
    controller.abort();
    await adapter.onLogout();
    response.release();
    await expect(result).rejects.toMatchObject({ name: "AbortError" });
    expect(save).not.toHaveBeenCalled();
    expect(link.revoke).toHaveBeenCalledExactlyOnceWith("a");
  });

  it("removes the old companion before a replacement mint can fail", async () => {
    const { adapter, plugin, calls, link } = setup();
    plugin.getCarLink = async () => ({ linkKey: carLinkKey(who) });
    await adapter.syncCarSession({ ...who, accessToken: "phone" });
    link.mint.mockRejectedValueOnce(new Error("offline"));
    await expect(adapter.linkCarAccount({ ...link, profileId: "kids" })).rejects.toThrow("offline");
    expect(calls.map((call) => call.method)).toEqual(["setCarSession", "clearCarSession", "setCarSession"]);
  });

  it("revokes a new companion if native storage rejects the write", async () => {
    const { adapter, save, link } = setup();
    save.mockRejectedValueOnce(new Error("storage"));
    await expect(adapter.linkCarAccount(link)).rejects.toThrow("storage");
    expect(link.revoke).toHaveBeenCalledExactlyOnceWith("a");
    await expect(adapter.linkCarAccount(link)).resolves.toBe(true);
  });

  it("finishes a native write, then wipes it before publishing the next login", async () => {
    const { adapter, controller, plugin, save, link } = setup();
    const storage = pause();
    const cleanup = pause();
    const operations: string[] = [];
    save.mockImplementation(async () => { await storage.pending; operations.push("saved"); });
    plugin.clearCarSession = async () => { await cleanup.pending; operations.push("cleared"); };
    plugin.setCarSession = async () => { operations.push("next"); };
    const result = adapter.linkCarAccount(link);
    await vi.waitFor(() => expect(save).toHaveBeenCalledOnce());
    controller.abort();
    const logout = adapter.onLogout();
    const next = adapter.syncCarSession({ ...who, accessToken: "next" });
    storage.release();
    await result;
    expect(operations).toEqual(["saved"]);
    cleanup.release();
    await Promise.all([logout, next]);
    expect(operations).toEqual(["saved", "cleared", "next"]);
  });

  it("keys by server, account and profile", () => {
    expect(carLinkKey({ baseUrl: "https://prism.example//", userId: "u", profileId: null })).toBe("https://prism.example|u|main");
    expect(carLinkKey({ baseUrl: "https://prism.example", userId: "u", profileId: "p" })).toBe("https://prism.example|u|p");
  });
});
