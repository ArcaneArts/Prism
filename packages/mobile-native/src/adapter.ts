import { openNativeStream, type NativeUploads, type PlatformAdapter, type UploadOwner } from "@prism/player";
import type { CarQueueItem, CarSessionOptions, PrismNativePlugin, RemoteCommandEvent } from "./definitions";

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
): PlatformAdapter & ReturnType<typeof mobileSessions> {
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
    ...mobileSessions(plugin),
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
    uploads: uploads(plugin),
    profilePins: {
      status: (key) => plugin.profilePinStatus({ key }),
      save: (key, pin) => plugin.saveProfilePin({ key, pin }),
      read: async (key) => (await plugin.readProfilePin({ key })).pin,
      forget: (key) => plugin.forgetProfilePin({ key }),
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
    resolveEncryptedStreamUrl(presignedUrl, decryption, contentType = "application/octet-stream", signal) {
      return openNativeStream(signal, async () => {
        await ensureLoopback();
        signal.throwIfAborted();
        return (await plugin.registerEncryptedStream({ presignedUrl, decryption, contentType })).url;
      }, (url) => plugin.unregisterEncryptedStream({ url }));
    },
    async downloadOfflineDecrypted(presignedUrl, decryption) {
      const { path } = await plugin.downloadOfflineDecrypted({ presignedUrl, decryption });
      return path;
    },
    async removeOfflineCopy(sourceObjectId) {
      await plugin.removeOfflineCopy({ sourceObjectId });
    },
    clearNowPlaying: () => plugin.clearNowPlaying(),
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
        video: extras?.video ?? false,
      });
    },
  };
}

function uploads(plugin: PrismNativePlugin): NativeUploads {
  /** The app sends with its own session. It has none until this login's was linked. */
  const linkedKey = async (owner: UploadOwner) => {
    const { linkKey } = await plugin.getCarLink();
    return linkKey === carLinkKey({ ...owner, profileId: null }) ? linkKey : null;
  };
  return {
    async send(owner, file, { encryption, ...upload }) {
      const linkKey = await linkedKey(owner);
      if (!linkKey) throw new Error("The app isn't signed in for uploads yet");
      const { url } = await plugin.prepareUpload({
        ...upload, linkKey, baseUrl: owner.baseUrl, sizeBytes: file.size,
        ...(encryption && { sealing: { key: encryption.file_key_b64, salt: encryption.file_salt_b64, chunkSize: encryption.chunk_size_bytes } }),
      });
      const response = await fetch(url, { method: "PUT", body: file });
      if (!response.ok) throw new Error(await response.text());
    },
    async list(owner) {
      const linkKey = await linkedKey(owner);
      const { uploads: handed } = await plugin.listUploads();
      return handed.filter((upload) => upload.linkKey === linkKey);
    },
    watch(listener) {
      const handle = plugin.addListener("uploadChanged", listener);
      return () => void handle.then((active) => active.remove());
    },
    retry: (uploadId) => plugin.retryUpload({ uploadId }),
    remove: (uploadId) => plugin.removeUpload({ uploadId }),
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

/** What `POST /api/v1/auth/companion` returns that the car needs. */
export interface CompanionAuth {
  access_token: string;
  refresh_token: string;
  expires_in_secs: number;
}

interface CarLink {
  baseUrl: string;
  userId: string;
  profileId: string | null;
  deviceId: string;
  signal: AbortSignal;
  mint(): Promise<CompanionAuth>;
  revoke(token: string): Promise<void>;
}

function mobileSessions(plugin: PrismNativePlugin) {
  let writes = Promise.resolve();
  let browsing: CarSessionOptions | null = null;
  const write = (operation: () => Promise<void>) => {
    const result = writes.then(operation);
    writes = result.catch(() => undefined);
    return result;
  };

  return {
    syncCarSession(session: CarSessionOptions | null) {
      browsing = session;
      return write(() => session ? plugin.setCarSession(session) : plugin.clearCarSession());
    },
    async linkCarAccount(link: CarLink): Promise<boolean> {
      const { signal, baseUrl, deviceId } = link;
      const linkKey = carLinkKey(link);
      await writes;
      signal.throwIfAborted();
      const { linkKey: stored } = await plugin.getCarLink();
      signal.throwIfAborted();
      if (stored === linkKey) return false;
      if (stored) {
        await write(async () => {
          signal.throwIfAborted();
          await plugin.clearCarSession();
          if (!signal.aborted && browsing) await plugin.setCarSession(browsing);
        });
      }
      signal.throwIfAborted();
      const auth = await link.mint();
      try {
        await write(async () => {
          signal.throwIfAborted();
          await plugin.setCarCredentials({
            baseUrl, deviceId, linkKey,
            refreshToken: auth.refresh_token,
            accessToken: auth.access_token,
            expiresInSecs: auth.expires_in_secs,
          });
        });
      } catch (error) {
        await link.revoke(auth.access_token).catch(() => undefined);
        throw error;
      }
      return true;
    },
    onLogout({ keepSecrets = false } = {}) {
      browsing = null;
      return write(async () => {
        const results = await Promise.allSettled([
          plugin.clearNowPlaying(), plugin.clearCarSession(), plugin.wipeOfflineVault(), plugin.clearProfilePins(),
          // Uploads of the other logins wait for them.
          ...(keepSecrets ? [] : [plugin.secureClear(), plugin.clearUploads()]),
        ]);
        const failure = results.find((result) => result.status === "rejected");
        if (failure) throw failure.reason;
      });
    },
  };
}

export function carLinkKey(who: { baseUrl: string; userId: string; profileId: string | null }): string {
  return `${who.baseUrl.replace(/\/+$/, "")}|${who.userId}|${who.profileId ?? "main"}`;
}

export function wireRemoteCommands(plugin: PrismNativePlugin, target: RemoteCommandTarget, profile: AbortSignal) {
  let active = true;
  const handle = plugin.addListener("remoteCommand", (event) => {
    if (active && !profile.aborted) dispatchRemoteCommand(target, event);
  }).catch(() => null);
  return () => {
    active = false;
    void handle.then((listener) => listener?.remove()).catch(() => {});
  };
}
