import type { RemoteCommandTarget } from "@prism/mobile-native";
import { openNativeStream } from "@prism/player";
import type {
  NativeMpvBridge,
  NativeMpvEventPayload,
  NativeMpvTrackPayload,
  PlatformAdapter,
} from "@prism/player";

interface TauriInternals {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: TauriInternals;
  }
}

export interface DesktopJobSummary {
  queued: number;
  running: number;
  cloud_waiting: number;
  failed_last_hour: number;
}

export interface DesktopStatus {
  worker_running: boolean;
  worker_url: string;
  loopback_url: string;
  jobs_paused: boolean;
  autostart_enabled: boolean;
  data_dir: string;
  jobs: DesktopJobSummary | null;
}

/** Controls for the worker embedded in the desktop app (`null` outside the desktop app). */
export interface DesktopWorkerApi {
  status(): Promise<DesktopStatus>;
  setJobsPaused(paused: boolean): Promise<boolean>;
  setAutostart(enabled: boolean): Promise<boolean>;
  rescanAllSources(): Promise<number>;
  restartWorker(): Promise<string>;
  openDataFolder(): Promise<void>;
}

export function desktopWorkerApi(): DesktopWorkerApi | null {
  const tauri = typeof window === "undefined" ? undefined : window.__TAURI_INTERNALS__;
  if (!tauri || typeof tauri.invoke !== "function") return null;
  return {
    status: () => tauri.invoke<DesktopStatus>("get_desktop_status"),
    setJobsPaused: (paused) => tauri.invoke<boolean>("toggle_jobs_paused", { paused }),
    setAutostart: (enabled) => tauri.invoke<boolean>("toggle_autostart", { enabled }),
    rescanAllSources: () => tauri.invoke<number>("rescan_all_sources"),
    restartWorker: () => tauri.invoke<string>("restart_worker"),
    openDataFolder: () => tauri.invoke<void>("open_worker_data_folder"),
  };
}

/**
 * When running inside the Prism Tauri v2 Desktop WebView, installs a native PlatformAdapter
 * backed by the local Rust loopback AES-256-GCM decryptor, offline decrypted cache,
 * native OS folder picker, and OS media controls.
 */
export function initDesktopBridge(): void {
  if (typeof window === "undefined") return;
  const tauri = window.__TAURI_INTERNALS__;
  if (!tauri || typeof tauri.invoke !== "function") return;

  const adapter: PlatformAdapter = {
    runtime: "desktop",
    async getSecret(key) {
      return localStorage.getItem(`prism_secret:${key}`);
    },
    async setSecret(key, value) {
      localStorage.setItem(`prism_secret:${key}`, value);
    },
    async deleteSecret(key) {
      localStorage.removeItem(`prism_secret:${key}`);
    },
    resolveEncryptedStreamUrl: (presignedUrl, decryption, contentType = "video/mp4", signal) =>
      openNativeStream(signal,
        () => tauri.invoke<string>("register_encrypted_stream", { presignedUrl, decryption, contentType }),
        (url) => tauri.invoke<void>("unregister_encrypted_stream", { url })),
    async downloadOfflineDecrypted(presignedUrl, decryption, signal) {
      signal?.throwIfAborted();
      // Allocate the handle before sending the URL so even an immediate abort
      // can retire the transfer before the native command starts.
      const downloadId = await tauri.invoke<number>("begin_offline_download");
      let discard: Promise<unknown> | undefined;
      const cancel = () => {
        discard ??= tauri.invoke("finish_offline_download", { downloadId, publish: false })
          .catch(() => console.warn("[prism] could not discard an offline download"));
      };
      signal?.addEventListener("abort", cancel, { once: true });
      window.addEventListener("pagehide", cancel, { once: true });
      try {
        signal?.throwIfAborted();
        await tauri.invoke("download_offline_decrypted", { downloadId, presignedUrl, decryption });
        signal?.throwIfAborted();
      } catch (error) {
        cancel();
        await discard;
        throw error;
      } finally {
        signal?.removeEventListener("abort", cancel);
        window.removeEventListener("pagehide", cancel);
      }
      return tauri.invoke<string>("finish_offline_download", { downloadId, publish: true });
    },
    offlineCopySizes: (sourceObjectIds) =>
      tauri.invoke<Record<string, number | null>>("offline_copy_sizes", { sourceObjectIds }),
    removeOfflineCopy: (sourceObjectId) => tauri.invoke<void>("remove_offline_copy", { sourceObjectId }),
    pickLocalFolder: () => tauri.invoke<string | null>("pick_local_folder"),
    updateNowPlaying: (title, artist, playing, extras) =>
      tauri.invoke<void>("update_now_playing", {
        title, artist, playing,
        durationMs: extras?.durationMs ? Math.round(extras.durationMs) : null,
        positionMs: extras?.positionMs == null ? null : Math.max(0, Math.round(extras.positionMs)),
      }),
    clearNowPlaying: () => tauri.invoke<void>("clear_now_playing"),
    mpv: createTauriMpvBridge(tauri),
  };

  window.__PRISM_PLATFORM__ = adapter;
  installTitleBar(tauri);
}

/** Standard macOS title bar height (no toolbar). */
const MAC_TITLEBAR_PX = 28;

/**
 * The macOS window uses `titleBarStyle: "Overlay"` (tauri.conf.json): the title bar is
 * transparent and the page extends under it, so the app header's blur continues behind the
 * "Prism" title and the traffic lights instead of meeting a separately blurred native bar.
 * This reserves that strip (`--titlebar-h`, read through `--app-inset-top` in index.css) and
 * makes it drag the window like a normal title bar. Full screen hides the title bar, so the
 * strip collapses there. Other platforms keep their native title bar and need none of this.
 */
function installTitleBar(tauri: TauriInternals): void {
  if (!navigator.userAgent.includes("Mac")) return;
  const root = document.documentElement;
  const setHeight = (fullscreen: boolean) =>
    root.style.setProperty("--titlebar-h", fullscreen ? "0px" : `${MAC_TITLEBAR_PX}px`);
  setHeight(false);

  const strip = document.createElement("div");
  strip.setAttribute("data-tauri-drag-region", "");
  strip.setAttribute("aria-hidden", "true");
  strip.style.cssText = "position:fixed;top:0;left:0;right:0;height:var(--titlebar-h);z-index:100";
  document.body.append(strip);

  const sync = () =>
    tauri.invoke<boolean>("plugin:window|is_fullscreen", { label: "main" }).then(setHeight, (err: unknown) => {
      console.warn("[prism] could not read the window's full-screen state", err);
    });
  window.addEventListener("resize", () => void sync());
  void sync();
}

function isRecord(val: unknown): val is Record<string, unknown> {
  return typeof val === "object" && val !== null;
}

export function listenForDesktopCommands(target: RemoteCommandTarget) {
  if (typeof window === "undefined" || window.__PRISM_PLATFORM__?.runtime !== "desktop") return;
  const onKey = (event: Event) => {
    if (!(event instanceof CustomEvent)) return;
    const key: unknown = event.detail;
    if (!isRecord(key)) return;
    switch (key.action) {
      case "play":
      case "pause":
      case "toggle":
      case "next":
      case "previous":
      case "stop":
        target[key.action]();
        break;
      case "seek":
        if (typeof key.positionMs === "number" && Number.isSafeInteger(key.positionMs) && key.positionMs >= 0) {
          target.seekTo(key.positionMs);
        }
        break;
      case "seekBy":
        if (typeof key.deltaMs === "number" && Number.isSafeInteger(key.deltaMs)) target.seekBy(key.deltaMs);
        break;
    }
  };
  window.addEventListener("prism:media-key", onKey);
  return () => window.removeEventListener("prism:media-key", onKey);
}

function isNativeMpvTrack(val: unknown): val is NativeMpvTrackPayload {
  return (
    isRecord(val) &&
    typeof val.id === "number" &&
    (val.source_index == null || (typeof val.source_index === "number" && Number.isInteger(val.source_index) && val.source_index >= 0)) &&
    (val.sidecar_id == null || typeof val.sidecar_id === "string") &&
    typeof val.track_type === "string" &&
    (val.title === null || typeof val.title === "string") &&
    (val.lang === null || typeof val.lang === "string") &&
    (val.codec === null || typeof val.codec === "string") &&
    typeof val.selected === "boolean"
  );
}

function isNativeMpvEventPayload(val: unknown): val is NativeMpvEventPayload {
  if (!isRecord(val) || typeof val.kind !== "string") return false;
  switch (val.kind) {
    case "position":
      return typeof val.position_ms === "number";
    case "duration":
      return typeof val.duration_ms === "number";
    case "tracks":
      return Array.isArray(val.tracks) && val.tracks.every(isNativeMpvTrack);
    case "buffering":
      return typeof val.buffering === "boolean";
    case "paused":
      return typeof val.paused === "boolean";
    case "eof":
      return true;
    case "error":
    case "playback_error":
      return typeof val.message === "string";
    default:
      return false;
  }
}

function createTauriMpvBridge(tauri: TauriInternals): NativeMpvBridge {
  return {
    load: ({ url, mode, startPositionMs, streamStartMs, subtitles }) =>
      tauri.invoke<void>("mpv_load", {
        url,
        mode: mode ?? "play",
        startPositionMs: startPositionMs ?? null,
        streamStartMs: streamStartMs ?? null,
        subtitles: subtitles ?? null,
      }),
    play: () => tauri.invoke<void>("mpv_play"),
    pause: () => tauri.invoke<void>("mpv_pause"),
    seek: (positionMs) => tauri.invoke<void>("mpv_seek", { positionMs }),
    setAudioTrack: (trackId) =>
      tauri.invoke<readonly NativeMpvTrackPayload[]>("mpv_set_audio_track", { trackId }),
    setSubtitleTrack: (trackId) =>
      tauri.invoke<readonly NativeMpvTrackPayload[]>("mpv_set_subtitle_track", { trackId }),
    setVolume: (volume) => tauri.invoke<void>("mpv_set_volume", { volume }),
    setRate: (rate) => tauri.invoke<void>("mpv_set_rate", { rate }),
    stop: () => tauri.invoke<void>("mpv_stop"),
    subscribe(listener) {
      const handler = (ev: Event) => {
        if (!(ev instanceof CustomEvent)) return;
        const detail: unknown = ev.detail;
        if (isNativeMpvEventPayload(detail)) {
          listener(detail);
        }
      };
      window.addEventListener("prism:mpv-event", handler);
      return () => window.removeEventListener("prism:mpv-event", handler);
    },
  };
}
