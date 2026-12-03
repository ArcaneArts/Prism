import type { PluginListenerHandle } from "@capacitor/core";
import type { S3DecryptionParamsDto } from "@prism/api-client";

/** Commands delivered from the lock screen, notification shade, headset, or CarPlay/Android Auto. */
export type RemoteCommandAction =
  | "play"
  | "pause"
  | "toggle"
  | "next"
  | "previous"
  | "skipForward"
  | "skipBackward"
  | "seek"
  | "stop";

export interface RemoteCommandEvent {
  action: RemoteCommandAction;
  /** Seconds for `skipForward` / `skipBackward` (15 or 30). */
  intervalSeconds?: number;
  /** Absolute position for `seek`. */
  positionMs?: number;
}

export interface NowPlayingInfo {
  title: string;
  artist?: string | null;
  album?: string | null;
  artworkUrl?: string | null;
  durationMs?: number | null;
  positionMs?: number | null;
  playbackRate?: number | null;
  playing: boolean;
  /** Spoken-word content (audiobooks/podcasts) gets 15s/30s skip controls instead of next/previous. */
  spokenWord?: boolean;
}

export interface BackgroundUploadRequest {
  /** Presigned PUT URL or worker upload URL. */
  url: string;
  method?: "PUT" | "POST";
  headers?: Record<string, string>;
  /** Absolute file path on device. */
  filePath: string;
}

export interface BackgroundUploadStatus {
  id: string;
  state: "queued" | "running" | "succeeded" | "failed";
  bytesSent: number;
  totalBytes: number;
  httpStatus?: number | null;
  error?: string | null;
}

export interface PrismNativePlugin {
  /** Starts (idempotently) the native `127.0.0.1:<ephemeral>` PrismCrypt v1 range decryptor. */
  startLoopback(): Promise<{ port: number }>;

  /**
   * Registers a presigned S3 URL + per-file AES-256-GCM params and returns a loopback URL
   * serving decrypted `206 Partial Content` byte ranges to `<audio>` / `<video>` / pdf.js.
   */
  registerEncryptedStream(options: {
    presignedUrl: string;
    decryption: S3DecryptionParamsDto;
    contentType: string;
  }): Promise<{ url: string }>;

  /** Downloads an encrypted object, decrypts it natively, and stores plaintext in the offline vault. */
  downloadOfflineDecrypted(options: {
    presignedUrl: string;
    decryption: S3DecryptionParamsDto;
  }): Promise<{ path: string; sizeBytes: number }>;

  hasOfflineCopy(options: { sourceObjectId: string }): Promise<{ available: boolean; path: string | null }>;
  removeOfflineCopy(options: { sourceObjectId: string }): Promise<void>;
  /** Deletes every decrypted file in the vault (called on logout). */
  wipeOfflineVault(): Promise<{ removedFiles: number }>;
  offlineVaultUsage(): Promise<{ files: number; bytes: number }>;

  /** iOS Keychain (`SecItem*`) / Android Keystore-wrapped secure storage. */
  secureGet(options: { key: string }): Promise<{ value: string | null }>;
  secureSet(options: { key: string; value: string }): Promise<void>;
  secureDelete(options: { key: string }): Promise<void>;
  secureClear(): Promise<void>;

  /** Activates background audio and publishes lock-screen Now Playing metadata. */
  updateNowPlaying(options: NowPlayingInfo): Promise<void>;
  clearNowPlaying(): Promise<void>;

  enqueueBackgroundUpload(options: BackgroundUploadRequest): Promise<{ id: string }>;
  getBackgroundUpload(options: { id: string }): Promise<BackgroundUploadStatus>;

  addListener(
    eventName: "remoteCommand",
    listener: (event: RemoteCommandEvent) => void
  ): Promise<PluginListenerHandle>;
  addListener(
    eventName: "backgroundUpload",
    listener: (event: BackgroundUploadStatus) => void
  ): Promise<PluginListenerHandle>;
  removeAllListeners(): Promise<void>;
}
