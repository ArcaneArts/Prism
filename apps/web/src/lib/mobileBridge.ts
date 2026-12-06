import { Capacitor } from "@capacitor/core";
import {
  PrismNative,
  createMobilePlatformAdapter,
  syncCarSession,
  wireRemoteCommands,
  type RemoteCommandTarget,
} from "@prism/mobile-native";
import { localDeviceId } from "../features/offline/offline";
import { useAudioStore } from "./audioStore";
import { useAuthStore } from "./store";

/** Routes lock-screen / headset / notification commands into the persistent audio player. */
export const audioRemoteCommandTarget: RemoteCommandTarget = {
  play: () => useAudioStore.getState().setPlaying(true),
  pause: () => useAudioStore.getState().setPlaying(false),
  toggle: () => useAudioStore.getState().togglePlay(),
  next: () => useAudioStore.getState().next(),
  previous: () => useAudioStore.getState().prev(),
  seekBy: (deltaMs) => {
    const s = useAudioStore.getState();
    const target = s.positionMs + deltaMs;
    s.requestSeekMs(s.durationMs > 0 ? Math.min(target, s.durationMs) : target);
  },
  seekTo: (positionMs) => useAudioStore.getState().requestSeekMs(positionMs),
  stop: () => useAudioStore.getState().stop(),
  playItems: (items, startIndex) =>
    useAudioStore.getState().playQueue(
      items.map((i) => ({
        id: i.id,
        title: i.title,
        subtitle: i.subtitle ?? null,
        authorOrArtist: i.subtitle ?? null,
        itemKind: i.itemKind,
        durationMs: i.durationMs ?? null,
        startPositionMs: i.startPositionMs,
      })),
      startIndex,
    ),
};

/** Android Auto browses the worker on its own, as whoever is signed in here. */
function wireCarSession(): void {
  let last = "";
  const push = () => {
    const { serverUrl, accessToken } = useAuthStore.getState();
    const baseUrl = serverUrl || window.location.origin;
    const key = `${baseUrl}|${accessToken ?? ""}`;
    if (key === last) return;
    last = key;
    void syncCarSession(PrismNative, { baseUrl, accessToken, deviceId: accessToken ? localDeviceId() : null }).catch(() => undefined);
  };
  push();
  useAuthStore.subscribe(push);
}

/**
 * When running inside the Prism Capacitor app (iOS/Android), installs the native PlatformAdapter
 * (`runtime: "mobile"`): Swift/Kotlin PrismCrypt v1 loopback decryptor, decrypted offline vault,
 * Keychain/Keystore secure storage and lock-screen media controls.
 */
export function initMobileBridge(): boolean {
  if (typeof window === "undefined" || !Capacitor.isNativePlatform()) return false;
  window.__PRISM_PLATFORM__ = createMobilePlatformAdapter(PrismNative);
  // The bundled app is served from capacitor://localhost (iOS) / https://localhost (Android), which
  // is never the worker; fall back to the local default until the user enters their server on the
  // login screen. Under `pnpm devios` / `devandroid` the page comes from the Vite dev server over
  // plain HTTP, whose /api proxy reaches the dev worker, so the page origin is used instead.
  if (window.location.protocol !== "http:") {
    window.__PRISM_DEFAULT_API_URL__ ??= "http://127.0.0.1:8420";
  }
  void wireRemoteCommands(PrismNative, audioRemoteCommandTarget);
  wireCarSession();
  return true;
}
