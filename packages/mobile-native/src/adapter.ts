import type { PluginListenerHandle } from "@capacitor/core";
import type { PlatformAdapter } from "@prism/player";
import type { CarQueueItem, PrismNativePlugin, RemoteCommandEvent } from "./definitions";

/** Secrets are namespaced so `secureClear` on logout only touches Prism-owned entries. */
const SECRET_PREFIX = "prism.";

/**
 * Builds the `window.__PRISM_PLATFORM__` adapter (`runtime: "mobile"`) on top of the native
 * Capacitor plugin. Encrypted S3 media is handed to the native loopback decryptor so
 * `<audio>` / `<video>` / pdf.js read decrypted byte ranges from `http://127.0.0.1:<port>`.
 */
export function createMobilePlatformAdapter(
  plugin: PrismNativePlugin,
  opts: { os?: string } = {},
): PlatformAdapter {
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

  // The AirPlay route picker and audio route are iOS-only plugin methods.
  const routes: Partial<PlatformAdapter> =
    opts.os === "ios"
      ? {
          async showAudioRoutePicker() {
            await plugin.showRoutePicker();
          },
          getAudioRoute: () => plugin.getAudioRoute(),
          onAudioRouteChange(listener) {
            const handle = plugin.addListener("audioRouteChanged", listener);
            return () => void handle.then((h) => h.remove());
          },
        }
      : {};

  return {
    ...routes,
    runtime: "mobile",
    offlineSync: {
      configure: (settings) => plugin.configureOfflineSync(settings),
      status: () => plugin.getOfflineSyncStatus(),
      async runNow(onProgress) {
        const handle = onProgress ? plugin.addListener("offlineSyncProgress", onProgress) : null;
        try {
          return await plugin.runOfflineSync();
        } finally {
          void handle?.then((h) => h.remove());
        }
      },
    },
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
      await plugin.clearCarSession();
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
  /** A queue picked on the car screen. */
  playItems?(items: CarQueueItem[], startIndex: number): void;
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
    case "playItems": {
      const items = Array.isArray(event.items) ? event.items.filter((i) => typeof i?.id === "string") : [];
      if (items.length === 0 || !target.playItems) break;
      const start = Math.min(Math.max(0, Math.trunc(event.startIndex ?? 0)), items.length - 1);
      target.playItems(items, start);
      break;
    }
  }
}

/** Keeps the native car session in step with sign-in: set while signed in, cleared after. */
export async function syncCarSession(
  plugin: Pick<PrismNativePlugin, "setCarSession" | "clearCarSession">,
  session: { baseUrl: string; accessToken: string | null; deviceId: string | null },
): Promise<void> {
  if (session.accessToken && session.baseUrl) {
    await plugin.setCarSession({ baseUrl: session.baseUrl, accessToken: session.accessToken, deviceId: session.deviceId });
  } else {
    await plugin.clearCarSession();
  }
}

/** What `POST /api/v1/auth/companion` returns that the car needs. */
export interface CompanionAuth {
  access_token: string;
  refresh_token: string;
  expires_in_secs: number;
}

/**
 * Gives the car its own session for playback with the app closed, when the stored one belongs to
 * someone else (another server, account or profile) or there is none. `mint` creates it on the
 * worker; it's only called when needed. Returns whether a new session was linked.
 */
export async function linkCarAccount(
  plugin: Pick<PrismNativePlugin, "getCarLink" | "setCarCredentials">,
  mint: () => Promise<CompanionAuth>,
  who: { baseUrl: string; userId: string; profileId: string | null; deviceId: string | null },
): Promise<boolean> {
  const linkKey = carLinkKey(who);
  const { linkKey: stored } = await plugin.getCarLink();
  if (stored === linkKey) return false;
  const auth = await mint();
  await plugin.setCarCredentials({
    baseUrl: who.baseUrl,
    refreshToken: auth.refresh_token,
    accessToken: auth.access_token,
    expiresInSecs: auth.expires_in_secs,
    deviceId: who.deviceId,
    linkKey,
  });
  return true;
}

export function carLinkKey(who: { baseUrl: string; userId: string; profileId: string | null }): string {
  return `${who.baseUrl.replace(/\/+$/, "")}|${who.userId}|${who.profileId ?? "main"}`;
}

export function wireRemoteCommands(
  plugin: PrismNativePlugin,
  target: RemoteCommandTarget
): Promise<PluginListenerHandle> {
  return plugin.addListener("remoteCommand", (event) => dispatchRemoteCommand(target, event));
}
