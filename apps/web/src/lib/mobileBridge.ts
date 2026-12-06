import { Capacitor } from "@capacitor/core";
import {
  PrismNative,
  createMobilePlatformAdapter,
  linkCarAccount,
  syncCarSession,
  wireRemoteCommands,
  type RemoteCommandTarget,
} from "@prism/mobile-native";
import { useAudioStore } from "./audioStore";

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

let relinkCar: (() => Promise<void>) | null = null;

/** After a profile switch: the car's own session moves to the new profile (no-op off mobile). */
export function relinkCarAccount(): void {
  void relinkCar?.().catch(() => undefined);
}

/**
 * Android Auto and CarPlay browse the worker on their own, as whoever is signed in here. While
 * the app runs, they use its token; for playback with the app closed, the car gets its own session
 * for the same account and profile (`POST /api/v1/auth/companion`), re-minted when the server,
 * account or profile changes and signed out with the app. The auth store and offline module load
 * lazily: they read `window` at import, and only the native shell gets this far.
 */
async function wireCarSession(): Promise<void> {
  const [{ useAuthStore, prismClient }, { localDeviceId }] = await Promise.all([
    import("./store"),
    import("../features/offline/offline"),
  ]);
  const link = async () => {
    const { serverUrl, accessToken, user } = useAuthStore.getState();
    if (!accessToken || !user) return;
    const baseUrl = serverUrl || window.location.origin;
    const { active_profile_id } = await prismClient.listProfiles();
    const platform = Capacitor.getPlatform() === "ios" ? "ios" : "android";
    await linkCarAccount(
      PrismNative,
      () =>
        prismClient.createCompanionSession({
          device_id: `car-${localDeviceId()}`,
          device_name: platform === "ios" ? "CarPlay and offline sync" : "Android Auto and offline sync",
          platform,
        }),
      { baseUrl, userId: user.id, profileId: active_profile_id ?? null, deviceId: localDeviceId() },
    );
  };
  relinkCar = link;
  let last = "";
  let linkedFor = "";
  const push = () => {
    const { serverUrl, accessToken, user } = useAuthStore.getState();
    const baseUrl = serverUrl || window.location.origin;
    const key = `${baseUrl}|${accessToken ?? ""}`;
    if (key === last) return;
    last = key;
    void syncCarSession(PrismNative, { baseUrl, accessToken, deviceId: accessToken ? localDeviceId() : null }).catch(() => undefined);
    const who = accessToken && user ? `${baseUrl}|${user.id}` : "";
    if (who && who !== linkedFor) {
      linkedFor = who;
      void link().catch(() => {
        linkedFor = "";
      });
    } else if (!who) {
      linkedFor = "";
    }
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
  window.__PRISM_PLATFORM__ = createMobilePlatformAdapter(PrismNative, { os: Capacitor.getPlatform() });
  // The bundled app is served from capacitor://localhost (iOS) / https://localhost (Android), which
  // is never the worker; fall back to the local default until the user enters their server on the
  // login screen. Under `pnpm devios` / `devandroid` the page comes from the Vite dev server over
  // plain HTTP, whose /api proxy reaches the dev worker, so the page origin is used instead.
  if (window.location.protocol !== "http:") {
    window.__PRISM_DEFAULT_API_URL__ ??= "http://127.0.0.1:8420";
  }
  void wireRemoteCommands(PrismNative, audioRemoteCommandTarget);
  void wireCarSession();
  return true;
}
