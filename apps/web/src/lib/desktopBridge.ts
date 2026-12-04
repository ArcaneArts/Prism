import type { PlatformAdapter } from "@prism/player";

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
    resolveEncryptedStreamUrl: (presignedUrl, decryption, mimeType = "video/mp4") =>
      tauri.invoke<string>("register_encrypted_stream", {
        presignedUrl,
        decryption,
        contentType: mimeType,
      }),
    downloadOfflineDecrypted: (presignedUrl, decryption) =>
      tauri.invoke<string>("download_offline_decrypted", {
        presignedUrl,
        decryption,
      }),
    pickLocalFolder: () => tauri.invoke<string | null>("pick_local_folder"),
    updateNowPlaying: (title, artist, playing) =>
      tauri.invoke<void>("update_now_playing", { title, artist, playing }),
  };

  window.__PRISM_PLATFORM__ = adapter;
}
