import type { PluginListenerHandle } from "@capacitor/core";
import type { PlatformAdapter } from "@prism/player";
import type { PrismNativePlugin, RemoteCommandEvent } from "./definitions";

/** Secrets are namespaced so `secureClear` on logout only touches Prism-owned entries. */
const SECRET_PREFIX = "prism.";

/**
 * Builds the `window.__PRISM_PLATFORM__` adapter (`runtime: "mobile"`) on top of the native
 * Capacitor plugin. Encrypted S3 media is handed to the native loopback decryptor so
 * `<audio>` / `<video>` / pdf.js read decrypted byte ranges from `http://127.0.0.1:<port>`.
 */
export function createMobilePlatformAdapter(plugin: PrismNativePlugin): PlatformAdapter {
  let loopbackReady: Promise<unknown> | null = null;
  const ensureLoopback = (): Promise<unknown> => {
    if (!loopbackReady) {
      loopbackReady = plugin.startLoopback().catch((err: unknown) => {
        loopbackReady = null;
        throw err;
      });
    }
    return loopbackReady;
  };

  return {
    runtime: "mobile",
    async getSecret(key) {
      const { value } = await plugin.secureGet({ key: SECRET_PREFIX + key });
      return value;
    },
    async setSecret(key, value) {
      await plugin.secureSet({ key: SECRET_PREFIX + key, value });
    },
    async deleteSecret(key) {
      await plugin.secureDelete({ key: SECRET_PREFIX + key });
    },
    async resolveEncryptedStreamUrl(presignedUrl, decryption, mimeType = "application/octet-stream") {
      await ensureLoopback();
      const { url } = await plugin.registerEncryptedStream({
        presignedUrl,
        decryption,
        contentType: mimeType,
      });
      return url;
    },
    async downloadOfflineDecrypted(presignedUrl, decryption) {
      const { path } = await plugin.downloadOfflineDecrypted({ presignedUrl, decryption });
      return path;
    },
    async removeOfflineCopy(sourceObjectId) {
      await plugin.removeOfflineCopy({ sourceObjectId });
    },
    async updateNowPlaying(title, artist, playing, extras) {
      await plugin.updateNowPlaying({
        title,
        artist,
        playing,
        album: extras?.album ?? null,
        artworkUrl: extras?.artworkUrl ?? null,
        durationMs: extras?.durationMs ?? null,
        positionMs: extras?.positionMs ?? null,
        playbackRate: extras?.playbackRate ?? null,
        spokenWord: extras?.spokenWord ?? false,
      });
    },
    async onLogout() {
      await plugin.clearNowPlaying();
      await plugin.wipeOfflineVault();
      await plugin.secureClear();
    },
  };
}

/** Player actions that lock-screen / headset / notification commands are routed to. */
export interface RemoteCommandTarget {
  play(): void;
  pause(): void;
  toggle(): void;
  next(): void;
  previous(): void;
  /** Relative seek in milliseconds (negative to go back). */
  seekBy(deltaMs: number): void;
  seekTo(positionMs: number): void;
  stop(): void;
}

export function dispatchRemoteCommand(target: RemoteCommandTarget, event: RemoteCommandEvent): void {
  switch (event.action) {
    case "play":
      target.play();
      break;
    case "pause":
      target.pause();
      break;
    case "toggle":
      target.toggle();
      break;
    case "next":
      target.next();
      break;
    case "previous":
      target.previous();
      break;
    case "skipForward":
      target.seekBy((event.intervalSeconds ?? 30) * 1000);
      break;
    case "skipBackward":
      target.seekBy(-(event.intervalSeconds ?? 15) * 1000);
      break;
    case "seek":
      if (typeof event.positionMs === "number" && Number.isFinite(event.positionMs)) {
        target.seekTo(Math.max(0, event.positionMs));
      }
      break;
    case "stop":
      target.stop();
      break;
  }
}

export function wireRemoteCommands(
  plugin: PrismNativePlugin,
  target: RemoteCommandTarget
): Promise<PluginListenerHandle> {
  return plugin.addListener("remoteCommand", (event) => dispatchRemoteCommand(target, event));
}
