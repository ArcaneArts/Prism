import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { OfflineRuleDto, OfflineRuleKind } from "@prism/api-client";
import { platformVault, syncDevice, type OfflineVaultAdapter, type SyncResult } from "@prism/player";
import { BookMarked, Headphones, ListMusic, Podcast, Tv, type LucideIcon } from "lucide-react";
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

/** "Next 3 episodes of each show you're watching", "Up to 20 from Road Trip". */
export function describeRule(r: Pick<OfflineRuleDto, "kind" | "item_count" | "target_name">): string {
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
  try {
    let id = localStorage.getItem(DEVICE_KEY);
    if (!id) {
      id = crypto.randomUUID();
      localStorage.setItem(DEVICE_KEY, id);
    }
    return id;
  } catch {
    return "this-device";
  }
}

export function localDeviceDefaults(): { device_name: string; platform: string } {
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
  const { workerId } = useAuthStore.getState();
  return platformVault({
    manifestKey: `prism_offline_vault:${workerId ?? "worker"}:${deviceId}`,
    store: localStorage,
    openSession: (f) =>
      prismClient.createPlaybackSession({
        item_id: f.item_id,
        media_file_id: f.media_file_id,
        start_position_ms: null,
        audio_stream_index: null,
        subtitle_stream_index: null,
        capabilities: { video_codecs: [], audio_codecs: [], containers: [], supports_s3_direct_decrypt: true, max_bitrate_bps: null },
      }),
    downloadDecrypted: (url, decryption) => platform.downloadOfflineDecrypted!(url, decryption),
    removeCopy: (sourceObjectId) => platform.removeOfflineCopy!(sourceObjectId),
  });
}

/** Runs a sync of this device and refreshes the device list and plan afterwards. */
export function useSyncNow(deviceId: string | null) {
  const qc = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<string | null>(null);
  const [result, setResult] = useState<SyncResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const vault = deviceId ? localVault(deviceId) : null;
  const run = async () => {
    if (!vault || !deviceId) return;
    setBusy(true);
    setError(null);
    try {
      const r = await syncDevice(prismClient, deviceId, vault, {
        onProgress: (p) =>
          setProgress(p.phase === "downloading" && p.file ? `Downloading ${p.file.title} (${p.index + 1} of ${p.total})` : p.phase === "removing" ? "Removing old files" : null),
      });
      setResult(r);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Sync failed");
    } finally {
      setBusy(false);
      setProgress(null);
      void qc.invalidateQueries({ queryKey: queryKeys.offlineDevices() });
      void qc.invalidateQueries({ queryKey: queryKeys.offlinePlan(deviceId) });
    }
  };
  return { available: vault !== null, busy, progress, result, error, run };
}
