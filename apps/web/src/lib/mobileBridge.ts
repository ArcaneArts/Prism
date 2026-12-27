import { Capacitor } from "@capacitor/core";
import { PrismClient } from "@prism/api-client";
import {
  PrismNative,
  createMobilePlatformAdapter,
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

let relinkCar: ((profileId: string | null) => void) | null = null;

/** After a profile switch: the car's own session moves to the new profile (no-op off mobile). */
export function relinkCarAccount(profileId: string | null): void {
  relinkCar?.(profileId);
}

/**
 * Android Auto and CarPlay browse the worker on their own, as whoever is signed in here. While
 * the app runs, they use its token; for playback with the app closed, the car gets its own session
 * for the same account and profile (`POST /api/v1/auth/companion`), re-minted when the server,
 * account or profile changes and signed out with the app. The auth store and offline module load
 * lazily: they read `window` at import, and only the native shell gets this far.
 */
async function wireCarSession(adapter: ReturnType<typeof createMobilePlatformAdapter>): Promise<void> {
  const [{ useAuthStore, prismClient }, { localDeviceId }] = await Promise.all([
    import("./store"),
    import("../features/offline/offline"),
  ]);
  const platform = Capacitor.getPlatform() === "ios" ? "ios" : "android";
  let linkedFor: AbortSignal | null = null;
  const link = async (signal: AbortSignal, knownProfile?: string | null) => {
    const { serverUrl, accessToken, user } = useAuthStore.getState();
    if (!accessToken || !user) return;
    const baseUrl = serverUrl || window.location.origin;
    const deviceId = localDeviceId();
    const profileId = knownProfile === undefined ? (await prismClient.listProfiles()).active_profile_id ?? null : knownProfile;
    await adapter.linkCarAccount({
      baseUrl, userId: user.id, profileId, deviceId, signal,
      mint: () => prismClient.createCompanionSession({
        device_id: `car-${deviceId}`,
        device_name: platform === "ios" ? "CarPlay and offline sync" : "Android Auto and offline sync",
        platform,
      }),
      revoke: (token) => new PrismClient({ baseUrl, getAccessToken: () => token }).logout(),
    });
  };
  const ensureLink = (profileId?: string | null) => {
    const signal = prismClient.profileSignal;
    if (linkedFor === signal || !useAuthStore.getState().user) return;
    linkedFor = signal;
    void link(signal, profileId).catch(() => {
      if (linkedFor === signal) linkedFor = null;
    });
  };
  relinkCar = ensureLink;
  const push = () => {
    const { serverUrl, accessToken } = useAuthStore.getState();
    if (!accessToken) return;
    const baseUrl = serverUrl || window.location.origin;
    void adapter.syncCarSession({ baseUrl, accessToken, deviceId: localDeviceId() }).catch(() => undefined);
    ensureLink();
  };
  if (useAuthStore.getState().accessToken) push();
  else void adapter.syncCarSession(null).catch(() => undefined);
  useAuthStore.subscribe((current, previous) => {
    if (current.accessToken !== previous.accessToken || current.serverUrl !== previous.serverUrl) push();
  });
  window.addEventListener("online", () => ensureLink());
}

/**
 * When running inside the Prism Capacitor app (iOS/Android), installs the native PlatformAdapter
 * (`runtime: "mobile"`): Swift/Kotlin PrismCrypt v1 loopback decryptor, decrypted offline vault,
 * Keychain/Keystore secure storage and lock-screen media controls.
 */
export function initMobileBridge(): boolean {
  if (typeof window === "undefined" || !Capacitor.isNativePlatform()) return false;
  const adapter = createMobilePlatformAdapter(PrismNative, { os: Capacitor.getPlatform() });
  window.__PRISM_PLATFORM__ = adapter;
  // The bundled app is served from capacitor://localhost (iOS) / https://localhost (Android), which
  // is never the worker; fall back to the local default until the user enters their server on the
  // login screen. Under `pnpm devios` / `devandroid` the page comes from the Vite dev server over
  // plain HTTP, whose /api proxy reaches the dev worker, so the page origin is used instead.
  if (window.location.protocol !== "http:") {
    window.__PRISM_DEFAULT_API_URL__ ??= "http://127.0.0.1:8420";
  }
  void wireCarSession(adapter);
  return true;
}

export function listenForMobileCommands(profile: AbortSignal, target = audioRemoteCommandTarget) {
  if (window.__PRISM_PLATFORM__?.runtime !== "mobile") return;
  return wireRemoteCommands(PrismNative, target, profile);
}
