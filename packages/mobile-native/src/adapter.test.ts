import { describe, expect, it } from "vitest";
import type { S3DecryptionParamsDto } from "@prism/api-client";
import {
  carLinkKey,
  createMobilePlatformAdapter,
  dispatchRemoteCommand,
  linkCarAccount,
  syncCarSession,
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
    const a = await adapter.resolveEncryptedStreamUrl!("https://s3/a", decryption, "audio/flac");
    const b = await adapter.resolveEncryptedStreamUrl!("https://s3/b", decryption);
    expect(a).toMatch(/^http:\/\/127\.0\.0\.1:41234\/stream\//);
    expect(a).not.toBe(b);
    expect(calls.filter((c) => c.method === "startLoopback")).toHaveLength(1);
    const regs = calls.filter((c) => c.method === "registerEncryptedStream");
    expect(regs.map((r) => (r.args as { contentType: string }).contentType)).toEqual([
      "audio/flac",
      "application/octet-stream",
    ]);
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
      },
    });
  });

  it("wipes the vault, lock-screen state, car session and secure storage on logout", async () => {
    const { plugin, calls, secrets } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    await adapter.setSecret("access_token", "a");
    await adapter.onLogout!();
    expect(calls.map((c) => c.method).slice(-4)).toEqual([
      "clearNowPlaying",
      "clearCarSession",
      "wipeOfflineVault",
      "secureClear",
    ]);
    expect(secrets.size).toBe(0);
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
    await syncCarSession(plugin, { baseUrl: "http://192.168.1.4:8420", accessToken: "tok", deviceId: "phone-1" });
    await syncCarSession(plugin, { baseUrl: "http://192.168.1.4:8420", accessToken: null, deviceId: "phone-1" });
    expect(calls).toEqual([
      { method: "setCarSession", args: { baseUrl: "http://192.168.1.4:8420", accessToken: "tok", deviceId: "phone-1" } },
      { method: "clearCarSession", args: undefined },
    ]);
  });
});

describe("linkCarAccount", () => {
  const who = { baseUrl: "http://192.168.1.4:8420/", userId: "u1", profileId: null, deviceId: "phone-1" };
  const auth = { access_token: "a", refresh_token: "r", expires_in_secs: 900 };

  it("mints and stores a car session when none matches, and leaves a matching one alone", async () => {
    let stored: string | null = null;
    const calls: unknown[] = [];
    const plugin = {
      async getCarLink() {
        return { linkKey: stored };
      },
      async setCarCredentials(opts: { linkKey: string }) {
        calls.push(opts);
        stored = opts.linkKey;
      },
    };
    let minted = 0;
    const mint = async () => {
      minted += 1;
      return auth;
    };
    expect(await linkCarAccount(plugin, mint, who)).toBe(true);
    expect(calls).toEqual([
      { baseUrl: who.baseUrl, refreshToken: "r", accessToken: "a", expiresInSecs: 900, deviceId: "phone-1", linkKey: "http://192.168.1.4:8420|u1|main" },
    ]);
    expect(await linkCarAccount(plugin, mint, who)).toBe(false);
    expect(minted).toBe(1);

    // A Kids profile gets its own car session.
    expect(await linkCarAccount(plugin, mint, { ...who, profileId: "kid" })).toBe(true);
    expect(stored).toBe("http://192.168.1.4:8420|u1|kid");
    expect(minted).toBe(2);
  });

  it("keys by server, account and profile", () => {
    expect(carLinkKey({ baseUrl: "https://prism.example//", userId: "u", profileId: null })).toBe("https://prism.example|u|main");
    expect(carLinkKey({ baseUrl: "https://prism.example", userId: "u", profileId: "p" })).toBe("https://prism.example|u|p");
  });
});
