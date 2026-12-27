import type { PluginListenerHandle } from "@capacitor/core";
import type { S3DecryptionParamsDto } from "@prism/api-client";
import type { NativeOfflineSyncReport, NativeOfflineSyncStatus, NativeUpload, NativeVaultEntry } from "@prism/player";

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
  | "stop"
  | "playItems";

/** One entry of a queue picked on Android Auto / CarPlay (`playItems`). */
export interface CarQueueItem {
  id: string;
  title: string;
  subtitle?: string | null;
  itemKind: string;
  durationMs?: number | null;
  /** Where this profile left off, or where the car asked to start. */
  startPositionMs?: number;
}

export interface RemoteCommandEvent {
  action: RemoteCommandAction;
  /** Seconds for `skipForward` / `skipBackward` (15 or 30). */
  intervalSeconds?: number;
  /** Absolute position for `seek`. */
  positionMs?: number;
  /** `playItems`: the queue and where to start in it. */
  items?: CarQueueItem[];
  startIndex?: number;
}

/** What Android Auto browses as: the worker, the access token and this install's offline device id. */
export interface CarSessionOptions {
  baseUrl: string;
  accessToken: string;
  deviceId?: string | null;
}

/**
 * The car's own session (`POST /api/v1/auth/companion`) for playback with the app closed.
 * `linkKey` (`baseUrl|userId|profile`) says whose it is, so the web layer knows when to re-mint.
 */
export interface CarCredentialsOptions {
  baseUrl: string;
  refreshToken: string;
  accessToken: string;
  expiresInSecs: number;
  deviceId?: string | null;
  linkKey: string;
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
  video?: boolean;
}

/** Where audio is playing (iOS `AVAudioSession.currentRoute`). */
export interface AudioRoute {
  /** The output's name ("Living Room"), joined for multi-room AirPlay, or "This device". */
  name: string;
  airplay: boolean;
  /** False while the phone's own speaker or receiver plays. */
  external: boolean;
}

export interface UploadHandover {
  uploadId: string;
  baseUrl: string;
  /** The session that sends it, as `getCarLink` names it. */
  linkKey: string;
  name: string;
  sizeBytes: number;
  partBytes: number;
  directS3: boolean;
  sealing?: { key: string; salt: string; chunkSize: number };
}

export interface HandedUpload extends NativeUpload {
  linkKey: string;
}

export interface OfflineSyncOptions {
  deviceId: string;
  enabled: boolean;
  wifiOnly: boolean;
  chargingOnly: boolean;
  manifest?: NativeVaultEntry[];
}

export interface OfflineSyncProgress {
  title: string;
  index: number;
  total: number;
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
  unregisterEncryptedStream(options: { url: string }): Promise<void>;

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
  /** Saves background sync settings and schedules (or cancels) the WorkManager / BGTaskScheduler job. */
  configureOfflineSync(options: OfflineSyncOptions): Promise<NativeOfflineSyncStatus>;
  getOfflineSyncStatus(): Promise<NativeOfflineSyncStatus>;
  /** Syncs now in the foreground; progress arrives as `offlineSyncProgress`. */
  runOfflineSync(): Promise<NativeOfflineSyncReport>;

  /** iOS Keychain (`SecItem*`) / Android Keystore-wrapped secure storage. */
  secureGet(options: { key: string }): Promise<{ value: string | null }>;
  secureSet(options: { key: string; value: string }): Promise<void>;
  secureDelete(options: { key: string }): Promise<void>;
  secureClear(): Promise<void>;

  profilePinStatus(options: { key: string }): Promise<{ available: boolean; saved: boolean }>;
  saveProfilePin(options: { key: string; pin: string }): Promise<void>;
  readProfilePin(options: { key: string }): Promise<{ pin: string }>;
  forgetProfilePin(options: { key: string }): Promise<void>;
  clearProfilePins(): Promise<void>;

  /** Activates background audio and publishes lock-screen Now Playing metadata. */
  updateNowPlaying(options: NowPlayingInfo): Promise<void>;
  clearNowPlaying(): Promise<void>;
  /** Android Auto browses the worker as this session; CarPlay reads it from the app. */
  setCarSession(options: CarSessionOptions): Promise<void>;
  /** Also signs the car's own session out on the worker and forgets it. */
  clearCarSession(): Promise<void>;
  /** Whose car session is stored natively (`null` when none). */
  getCarLink(): Promise<{ linkKey: string | null }>;
  /** Hands the car its own session, replacing (and signing out) any earlier one. */
  setCarCredentials(options: CarCredentialsOptions): Promise<void>;

  /** iOS only: opens the system AirPlay / audio output picker (`AVRoutePickerView`). */
  showRoutePicker(): Promise<void>;
  /** iOS only: the current audio output. */
  getAudioRoute(): Promise<AudioRoute>;

  /** Returns an address that takes the file in one `PUT`. The app uploads it from then on. */
  prepareUpload(options: UploadHandover): Promise<{ url: string }>;
  listUploads(): Promise<{ uploads: HandedUpload[] }>;
  retryUpload(options: { uploadId: string }): Promise<void>;
  removeUpload(options: { uploadId: string }): Promise<void>;
  clearUploads(): Promise<void>;

  addListener(
    eventName: "remoteCommand",
    listener: (event: RemoteCommandEvent) => void
  ): Promise<PluginListenerHandle>;
  addListener(
    eventName: "offlineSyncProgress",
    listener: (event: OfflineSyncProgress) => void
  ): Promise<PluginListenerHandle>;
  addListener(eventName: "audioRouteChanged", listener: (event: AudioRoute) => void): Promise<PluginListenerHandle>;
  addListener(
    eventName: "uploadChanged",
    listener: (event: HandedUpload) => void
  ): Promise<PluginListenerHandle>;
  removeAllListeners(): Promise<void>;
}
