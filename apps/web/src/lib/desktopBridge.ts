import type { PlatformAdapter } from "@prism/player";

interface TauriInternals {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: TauriInternals;
  }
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
