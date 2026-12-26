import { useCallback, useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { LoginRequest, OfflineRuleDto, OfflineRuleKind } from "@prism/api-client";
import {
  platformVault,
  syncDevice,
  type NativeOfflineSync,
  type NativeOfflineSyncStatus,
  type NativeVaultEntry,
  type OfflineVaultAdapter,
} from "@prism/player";
import { errorText, toast } from "@prism/ui";
import { BookMarked, Headphones, ListMusic, Podcast, Tv, type LucideIcon } from "lucide-react";
import { rememberDownloads } from "../../lib/downloads";
import { deviceId } from "../../lib/ids";
import { queryKeys } from "../../lib/queries";
import { prismClient, useAuthStore } from "../../lib/store";

export const RULE_KINDS: { kind: OfflineRuleKind; label: string; icon: LucideIcon; needsTarget: boolean }[] = [
  { kind: "next_episodes", label: "Next episodes", icon: Tv, needsTarget: false },
  { kind: "audiobook_in_progress", label: "Audiobooks in progress", icon: Headphones, needsTarget: false },
  { kind: "podcast_latest", label: "Latest podcast episodes", icon: Podcast, needsTarget: false },
  { kind: "playlist", label: "A playlist", icon: ListMusic, needsTarget: true },
  { kind: "bookshelf", label: "A bookshelf", icon: BookMarked, needsTarget: true },
];

export const ruleIcon = (kind: OfflineRuleKind) => RULE_KINDS.find((k) => k.kind === kind)?.icon ?? Tv;

const UNAVAILABLE_TARGETS: Record<OfflineRuleKind, string> = {
  next_episodes: "Show unavailable",
  audiobook_in_progress: "Audiobook unavailable",
  podcast_latest: "Podcast unavailable",
  playlist: "Playlist unavailable",
  bookshelf: "Bookshelf unavailable",
};

/** "Next 3 episodes of each show you're watching", "Up to 20 from Road Trip". */
export function describeRule(r: Pick<OfflineRuleDto, "kind" | "item_count" | "target_name" | "target_unavailable">): string {
  if (r.target_unavailable) return UNAVAILABLE_TARGETS[r.kind];
  const n = r.item_count;
  switch (r.kind) {
    case "next_episodes":
      return r.target_name ? `Next ${n} episodes of ${r.target_name}` : `Next ${n} episodes of each show you're watching`;
    case "audiobook_in_progress":
      return r.target_name ? r.target_name : n === 1 ? "The audiobook you're listening to" : `Up to ${n} audiobooks you're listening to`;
    case "podcast_latest":
      return r.target_name ? `Latest ${n} of ${r.target_name}` : `Latest ${n} episodes of each podcast you play`;
    case "playlist":
      return `Up to ${n} from ${r.target_name ?? "a playlist"}`;
    case "bookshelf":
      return `Up to ${n} books from ${r.target_name ?? "a bookshelf"}`;
  }
}

const DEVICE_KEY = "prism_offline_device_id";

/** This install's offline device id: random, kept in local storage. */
export function localDeviceId(): string {
  return deviceId(DEVICE_KEY);
}

export function localDeviceDefaults(): Pick<LoginRequest, "device_name" | "platform"> {
  const runtime = window.__PRISM_PLATFORM__?.runtime ?? "web";
  const ua = navigator.userAgent;
  if (runtime === "desktop") return { device_name: /Mac/.test(ua) ? "This Mac" : "This computer", platform: "desktop" };
  if (runtime === "mobile") {
    if (/iPad/.test(ua)) return { device_name: "iPad", platform: "ios" };
    if (/iPhone/.test(ua)) return { device_name: "iPhone", platform: "ios" };
    return { device_name: "Android", platform: "android" };
  }
  return { device_name: "This browser", platform: "web" };
}

/**
 * This device's vault, if the app has one (desktop app, iOS, Android). A browser has none, so
 * its rules can be managed but nothing syncs here.
 */
export function localVault(deviceId: string): OfflineVaultAdapter | null {
  const platform = window.__PRISM_PLATFORM__;
  if (!platform?.downloadOfflineDecrypted || !platform.removeOfflineCopy) return null;
  return platformVault({
    signal: prismClient.profileSignal,
    manifestKey: vaultManifestKey(deviceId),
    copySizes: platform.offlineCopySizes,
    store: localStorage,
    openDownload: (request) => prismClient.openOfflineDownload(deviceId, request),
    downloadDecrypted: (url, decryption, signal) => platform.downloadOfflineDecrypted!(url, decryption, signal),
    removeCopy: (sourceObjectId) => platform.removeOfflineCopy!(sourceObjectId),
  });
}

function vaultManifestKey(deviceId: string): string {
  const { workerId } = useAuthStore.getState();
  return `prism_offline_vault:${workerId ?? "worker"}:${deviceId}`;
}

/** The files on this device, for the profile that registered it. */
async function heldFiles(deviceId: string): Promise<NativeVaultEntry[]> {
  const native = nativeSync();
  if (native) {
    const status = await native.status();
    return status.deviceId === deviceId ? status.held : [];
  }
  // Listing also drops entries whose file is gone.
  await localVault(deviceId)?.list();
  return webVaultManifest(deviceId);
}

/** Keeps the list of downloads in step with the files. A background sync may have changed them. */
export async function refreshDownloads(): Promise<void> {
  const id = localDeviceId();
  await rememberDownloads(id, await heldFiles(id), prismClient.profileSignal);
}

/** What the web layer's vault recorded, handed to the native sync so nothing downloads twice. */
function webVaultManifest(deviceId: string): NativeVaultEntry[] {
  try {
    const v = JSON.parse(localStorage.getItem(vaultManifestKey(deviceId)) ?? "[]") as unknown;
    return Array.isArray(v) ? (v as NativeVaultEntry[]) : [];
  } catch {
    return [];
  }
}

/** The phone's native sync (it also runs in the background), or null in browsers and on desktop. */
function nativeSync(): NativeOfflineSync | null {
  return window.__PRISM_PLATFORM__?.offlineSync ?? null;
}

type BackgroundSettings = Pick<NativeOfflineSyncStatus, "enabled" | "wifiOnly" | "chargingOnly">;

/** Makes sure the native sync works for `deviceId`, keeping its settings if it already does. */
async function configureNative(
  native: NativeOfflineSync,
  deviceId: string,
  signal: AbortSignal,
  patch: Partial<BackgroundSettings> = {},
) {
  const current = await native.status();
  signal.throwIfAborted();
  const mine = current.deviceId === deviceId;
  if (mine && Object.keys(patch).length === 0) return current;
  return native.configure({
    deviceId,
    enabled: patch.enabled ?? (mine && current.enabled),
    wifiOnly: patch.wifiOnly ?? (mine ? current.wifiOnly : true),
    chargingOnly: patch.chargingOnly ?? (mine ? current.chargingOnly : false),
    manifest: webVaultManifest(deviceId),
  });
}

/** Phones: the background sync switches for this device and what the last run did. */
export function useBackgroundSync(deviceId: string | null) {
  const native = nativeSync();
  const [status, setStatus] = useState<NativeOfflineSyncStatus | null>(null);
  const [saving, setSaving] = useState(false);
  const refresh = useCallback(async () => {
    if (!native || !deviceId) return;
    try {
      setStatus(await native.status());
    } catch {
      setStatus(null);
    }
  }, [native, deviceId]);
  useEffect(() => {
    void refresh();
  }, [refresh]);
  const update = async (patch: Partial<BackgroundSettings>) => {
    if (!native || !deviceId) return;
    const signal = prismClient.profileSignal;
    setSaving(true);
    try {
      const next = await configureNative(native, deviceId, signal, patch);
      if (!signal.aborted) setStatus(next);
    } catch (err) {
      if (!signal.aborted) toast(errorText(err), "error");
    } finally {
      setSaving(false);
    }
  };
  const mine = status?.deviceId === deviceId ? status : null;
  return {
    available: native !== null && deviceId !== null,
    enabled: mine?.enabled ?? false,
    wifiOnly: mine?.wifiOnly ?? true,
    chargingOnly: mine?.chargingOnly ?? false,
    last: mine?.last ?? null,
    scheduleError: mine?.scheduleError ?? null,
    saving,
    update,
    refresh,
  };
}

/** Why a native run ended early, in words for the device card. */
function stoppedText(reason: string): string {
  if (reason === "not signed in") return "This device's sync session isn't linked yet. Try again in a moment.";
  if (reason === "waiting for Wi-Fi") return "Waiting for Wi-Fi.";
  return "Sync stopped before it finished.";
}

/**
 * Runs a sync of this device and refreshes the device list and plan afterwards. On phones the
 * native sync does the work, the same one that runs in the background.
 */
export function useSyncNow(deviceId: string | null, onFinished?: () => void) {
  const qc = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<string | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const native = nativeSync();
  const vault = deviceId && !native ? localVault(deviceId) : null;
  const run = async () => {
    if (!deviceId || (!native && !vault)) return;
    const signal = prismClient.profileSignal;
    setBusy(true);
    setError(null);
    setWarning(null);
    const downloading = (title: string, index: number, total: number) =>
      setProgress(`Downloading ${title} (${index + 1} of ${total})`);
    try {
      if (native) {
        await configureNative(native, deviceId, signal);
        signal.throwIfAborted();
        const r = await native.runNow((p) => downloading(p.title, p.index, p.total));
        if (signal.aborted) return;
        if (r.stoppedReason) setError(stoppedText(r.stoppedReason));
        else setWarning(r.failed[0]?.error ?? null);
      } else if (vault) {
        const r = await syncDevice(prismClient, deviceId, vault, {
          signal,
          onProgress: (p) =>
            p.phase === "downloading" && p.file
              ? downloading(p.file.title, p.index, p.total)
              : setProgress(p.phase === "removing" ? "Removing old files" : null),
        });
        if (!signal.aborted) setWarning(r.failed[0]?.error ?? null);
      }
    } catch (e) {
      if (!signal.aborted) setError(e instanceof Error ? e.message : "Sync failed");
    } finally {
      setBusy(false);
      setProgress(null);
      if (!signal.aborted) {
        onFinished?.();
        void qc.invalidateQueries({ queryKey: queryKeys.offlineDevices() });
        void qc.invalidateQueries({ queryKey: queryKeys.offlinePlan(deviceId) });
        void refreshDownloads().catch(() => undefined)
          .then(() => qc.invalidateQueries({ queryKey: queryKeys.downloads() }));
      }
    }
  };
  return { available: native !== null || vault !== null, busy, progress, warning, error, run };
}
