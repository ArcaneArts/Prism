import { describe, expect, it } from "vitest";
import type { S3DecryptionParamsDto } from "@prism/api-client";
import { createMobilePlatformAdapter, dispatchRemoteCommand, type RemoteCommandTarget } from "./adapter";
import type { PrismNativePlugin } from "./definitions";

type Call = { method: string; args: unknown };

function recordingPlugin(): { plugin: PrismNativePlugin; calls: Call[]; secrets: Map<string, string> } {
  const calls: Call[] = [];
  const secrets = new Map<string, string>();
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
    async wipeOfflineVault() {
      record("wipeOfflineVault");
      return { removedFiles: 2 };
    },
  } as unknown as PrismNativePlugin;
  return { plugin, calls, secrets };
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

  it("wipes the vault, lock-screen state and secure storage on logout", async () => {
    const { plugin, calls, secrets } = recordingPlugin();
    const adapter = createMobilePlatformAdapter(plugin);
    await adapter.setSecret("access_token", "a");
    await adapter.onLogout!();
    expect(calls.map((c) => c.method).slice(-3)).toEqual([
      "clearNowPlaying",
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
});
