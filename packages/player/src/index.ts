import type { S3DecryptionParamsDto } from "@prism/api-client";
import type { NativeMpvBridge } from "./playerEngine";

export * from "./audioQueue";
export * from "./comicArchive";
export * from "./linkRenewal";
export * from "./loudness";
export * from "./mediaTimeline";
export * from "./offlineSync";
export * from "./playerEngine";
export * from "./prismcrypt";
export * from "./progressQueue";
export * from "./rangeServe";
export * from "./readerTransport";
export * from "./skipSilence";
export * from "./trickplay";
export * from "./upNext";
export * from "./watchParty";

/** Optional extended Now Playing metadata used by native lock-screen / OS media controls. */
export interface NowPlayingExtras {
  durationMs?: number | null;
  positionMs?: number | null;
  playbackRate?: number | null;
  artworkUrl?: string | null;
  album?: string | null;
  /** Audiobooks & podcasts: expose 15s/30s skip instead of next/previous track. */
  spokenWord?: boolean;
  /** Video uses skip controls too, with the system's video audio session. */
  video?: boolean;
}

/** Where audio is playing, on platforms that can tell (iOS). */
export interface AudioRouteInfo {
  name: string;
  airplay: boolean;
  external: boolean;
}

/** A file the native vault holds, keyed the way the web layer's vault manifest is. */
export interface NativeVaultEntry {
  mediaFileId: string;
  sourceObjectId: string;
  bytes: number;
}

/** One native sync run. `stoppedReason` says why it ended early ("waiting for Wi-Fi", "stopped"). */
export interface NativeOfflineSyncReport {
  downloaded: string[];
  removed: string[];
  failed: { mediaFileId: string; title: string; error: string }[];
  heldFiles: number;
  heldBytes: number;
  stoppedReason?: string | null;
  retry: boolean;
}

export interface NativeOfflineSyncStatus {
  enabled: boolean;
  wifiOnly: boolean;
  chargingOnly: boolean;
  deviceId: string | null;
  held: NativeVaultEntry[];
  /** The last run, background or "Sync now", with `finishedAt` in epoch ms. */
  last: (NativeOfflineSyncReport & { finishedAt: number }) | null;
  /** iOS: why the system refused the next background run, if it did. */
  scheduleError?: string | null;
}

export interface NativeOfflineSyncSettings {
  deviceId: string;
  enabled: boolean;
  wifiOnly: boolean;
  chargingOnly: boolean;
  /** What the web layer's vault manifest records, handed over once so nothing downloads twice. */
  manifest?: NativeVaultEntry[];
}

export interface NativeOfflineSync {
  configure(settings: NativeOfflineSyncSettings): Promise<NativeOfflineSyncStatus>;
  status(): Promise<NativeOfflineSyncStatus>;
  runNow(onProgress?: (p: { title: string; index: number; total: number }) => void): Promise<NativeOfflineSyncReport>;
}

/** Whose uploads these are. Only the main profile uploads. */
export interface UploadOwner {
  baseUrl: string;
  userId: string;
}

export interface NativeUpload {
  uploadId: string;
  name: string;
  sizeBytes: number;
  sentBytes: number;
  totalBytes: number;
  finished: boolean;
  /** Why it was refused. It stays until it is retried or removed. */
  refusal: string | null;
  /** Waits for a connection, and goes on by itself. */
  waiting: boolean;
}

/** Phone shells: uploads that go on while the app is in the background, and after it was closed. */
export interface NativeUploads {
  /** Hands over a file whose upload the worker has reserved. Throws if the app can't take it. */
  send(owner: UploadOwner, file: Blob, upload: {
    uploadId: string;
    name: string;
    partBytes: number;
    directS3: boolean;
    encryption: S3DecryptionParamsDto | null;
  }): Promise<void>;
  /** What this login handed over, until it is removed. */
  list(owner: UploadOwner): Promise<NativeUpload[]>;
  watch(listener: (upload: NativeUpload) => void): () => void;
  retry(uploadId: string): Promise<void>;
  /** Forgets the upload and its file. The session on the worker stays. */
  remove(uploadId: string): Promise<void>;
}

/** Each native URL owns a file key. Retire it even if the bridge replies after close. */
export async function openNativeStream(
  signal: AbortSignal,
  register: () => Promise<string>,
  unregister: (url: string) => Promise<void>,
): Promise<string> {
  signal.throwIfAborted();
  let url: string | undefined;
  let closed = false;
  const close = () => {
    closed = true;
    signal.removeEventListener("abort", close);
    globalThis.window?.removeEventListener("pagehide", close);
    if (url) {
      void unregister(url).catch(() => console.warn("[prism] could not release a native stream"));
      url = undefined;
    }
  };
  signal.addEventListener("abort", close, { once: true });
  globalThis.window?.addEventListener("pagehide", close, { once: true });
  try {
    url = await register();
    if (closed) throw new DOMException("Playback closed", "AbortError");
    return url;
  } catch (error) {
    close();
    throw error;
  }
}

export interface PlatformAdapter {
  readonly runtime: "web" | "desktop" | "mobile";
  getSecret(key: string): Promise<string | null>;
  setSecret(key: string, value: string): Promise<void>;
  deleteSecret(key: string): Promise<void>;
  /** A separate device-only store. Reading a PIN requires a fresh biometric prompt. */
  profilePins?: {
    status(key: string): Promise<{ available: boolean; saved: boolean }>;
    save(key: string, pin: string): Promise<void>;
    read(key: string): Promise<string>;
    forget(key: string): Promise<void>;
  };
  resolveEncryptedStreamUrl?(
    presignedUrl: string,
    params: S3DecryptionParamsDto,
    mimeType: string | undefined,
    signal: AbortSignal,
  ): Promise<string>;
  downloadOfflineDecrypted?(
    presignedUrl: string,
    params: S3DecryptionParamsDto,
    signal?: AbortSignal
  ): Promise<string>;
  /** Desktop reports bytes on disk, or null when a copy is missing. */
  offlineCopySizes?(sourceObjectIds: string[]): Promise<Record<string, number | null>>;
  /** Deletes one decrypted file from the offline vault (by source object). */
  removeOfflineCopy?(sourceObjectId: string): Promise<void>;
  pickLocalFolder?(): Promise<string | null>;
  updateNowPlaying?(
    title: string,
    artist: string | null,
    playing: boolean,
    extras?: NowPlayingExtras
  ): Promise<void>;
  clearNowPlaying?(): Promise<void>;
  /** iOS shell: opens the system AirPlay / audio output picker. */
  showAudioRoutePicker?(): Promise<void>;
  /** iOS shell: the current audio output. */
  getAudioRoute?(): Promise<AudioRouteInfo>;
  /** iOS shell: calls `listener` whenever the audio output changes; returns an unsubscribe. */
  onAudioRouteChange?(listener: (route: AudioRouteInfo) => void): () => void;
  /** Optional desktop native libmpv bridge (Tauri runtime). */
  mpv?: NativeMpvBridge;
  /** Phone shells: the native offline sync that also runs in the background (WorkManager / BGTaskScheduler). */
  offlineSync?: NativeOfflineSync;
  uploads?: NativeUploads;
  /**
   * Called on sign-out and on a switch to another server: wipes decrypted offline caches, cached
   * file keys, and secure tokens unless `keepSecrets`.
   */
  onLogout?(options?: { keepSecrets?: boolean }): Promise<void>;
}

export * from "./epubCfi";
export * from "./annotationsMarkdown";
