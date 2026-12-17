import type { S3DecryptionParamsDto } from "@prism/api-client";
import type { NativeMpvBridge } from "./playerEngine";

export * from "./audioQueue";
export * from "./comicArchive";
export * from "./linkRenewal";
export * from "./loudness";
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

export interface PlatformAdapter {
  readonly runtime: "web" | "desktop" | "mobile";
  getSecret(key: string): Promise<string | null>;
  setSecret(key: string, value: string): Promise<void>;
  deleteSecret(key: string): Promise<void>;
  resolveEncryptedStreamUrl?(
    presignedUrl: string,
    params: S3DecryptionParamsDto,
    mimeType?: string
  ): Promise<string>;
  downloadOfflineDecrypted?(
    presignedUrl: string,
    params: S3DecryptionParamsDto
  ): Promise<string>;
  /** Deletes one decrypted file from the offline vault (by source object). */
  removeOfflineCopy?(sourceObjectId: string): Promise<void>;
  pickLocalFolder?(): Promise<string | null>;
  updateNowPlaying?(
    title: string,
    artist: string | null,
    playing: boolean,
    extras?: NowPlayingExtras
  ): Promise<void>;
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
  /** Called on sign-out: wipe decrypted offline caches, cached file keys, and secure tokens. */
  onLogout?(): Promise<void>;
}

const KEY_CACHE_PREFIX = "prism_file_key:";

export function cacheFileDecryptionKey(
  workerId: string,
  params: S3DecryptionParamsDto
): void {
  try {
    localStorage.setItem(
      `${KEY_CACHE_PREFIX}${workerId}:${params.source_object_id}`,
      JSON.stringify(params)
    );
  } catch {
    // ignore quota errors
  }
}

export function clearCachedFileKeys(): void {
  try {
    const toRemove: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k?.startsWith(KEY_CACHE_PREFIX)) toRemove.push(k);
    }
    toRemove.forEach((k) => localStorage.removeItem(k));
  } catch {
    // ignore
  }
}
export * from "./epubCfi";
export * from "./annotationsMarkdown";
