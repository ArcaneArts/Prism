import type { OfflineDownloadRequest, OfflinePlanFileDto, OfflinePlanResponse, S3DecryptionParamsDto } from "@prism/api-client";

/**
 * Offline auto-sync: makes a device's vault match the worker's plan.
 *
 * The worker evaluates the device's rules (`GET /api/v1/offline/plan`) and returns the files it
 * should hold, in priority order and within its budget. This module only diffs and applies:
 * removals first (to free space), then downloads in plan order. A failed download is recorded
 * and the rest carry on. Any vault fits the adapter: the mobile `OfflineVault` plugin, the
 * desktop app's decrypted cache, or a fake in tests.
 */

export type PlannedFile = Pick<OfflinePlanFileDto, "media_file_id" | "item_id" | "size_bytes" | "title" | "encrypted">;

export interface VaultEntry {
  mediaFileId: string;
  bytes: number;
}

export interface OfflineVaultAdapter {
  list(): Promise<VaultEntry[]>;
  download(file: PlannedFile): Promise<VaultEntry>;
  remove(mediaFileId: string): Promise<void>;
}

export interface SyncDiff {
  download: PlannedFile[];
  remove: VaultEntry[];
  keep: VaultEntry[];
}

/** What to fetch (plan order, each file once), what to drop, and what already matches. */
export function diffPlan(plan: readonly PlannedFile[], held: readonly VaultEntry[]): SyncDiff {
  const wanted = new Map(plan.map((f) => [f.media_file_id, f.size_bytes]));
  const keep = held.filter((h) => wanted.get(h.mediaFileId) === h.bytes);
  const heldIds = new Set(keep.map((h) => h.mediaFileId));
  const seen = new Set<string>();
  const download: PlannedFile[] = [];
  for (const f of plan) {
    if (heldIds.has(f.media_file_id) || seen.has(f.media_file_id)) continue;
    seen.add(f.media_file_id);
    download.push(f);
  }
  return {
    download,
    remove: held.filter((h) => !wanted.has(h.mediaFileId)),
    keep,
  };
}

export interface SyncProgress {
  phase: "removing" | "downloading" | "done";
  file?: PlannedFile;
  index: number;
  total: number;
}

export interface SyncResult {
  downloaded: VaultEntry[];
  removed: string[];
  failed: { file: PlannedFile; error: string }[];
  /** What the vault holds afterwards, to report back to the worker. */
  held: VaultEntry[];
  cancelled: boolean;
}

export async function reconcile(
  plan: readonly PlannedFile[],
  vault: OfflineVaultAdapter,
  opts: { signal?: AbortSignal; onProgress?: (p: SyncProgress) => void } = {},
): Promise<SyncResult> {
  const held = await vault.list();
  const diff = diffPlan(plan, held);
  const result: SyncResult = { downloaded: [], removed: [], failed: [], held: [], cancelled: false };
  const holding = new Map([...diff.keep, ...diff.remove].map((h) => [h.mediaFileId, h]));

  for (const [i, entry] of diff.remove.entries()) {
    if (opts.signal?.aborted) {
      result.cancelled = true;
      break;
    }
    opts.onProgress?.({ phase: "removing", index: i, total: diff.remove.length });
    await vault.remove(entry.mediaFileId);
    holding.delete(entry.mediaFileId);
    result.removed.push(entry.mediaFileId);
  }

  for (const [i, file] of diff.download.entries()) {
    if (result.cancelled || opts.signal?.aborted) {
      result.cancelled = true;
      break;
    }
    opts.onProgress?.({ phase: "downloading", file, index: i, total: diff.download.length });
    try {
      const entry = await vault.download(file);
      holding.set(entry.mediaFileId, entry);
      result.downloaded.push(entry);
    } catch (e) {
      result.failed.push({ file, error: e instanceof Error ? e.message : String(e) });
    }
  }

  if (opts.signal?.aborted) result.cancelled = true;
  opts.onProgress?.({ phase: "done", index: 0, total: 0 });
  result.held = [...holding.values()];
  return result;
}

/** The parts of the API client a sync needs. */
export interface OfflineSyncClient {
  getOfflinePlan(deviceId: string): Promise<OfflinePlanResponse>;
  reportOfflineFiles(deviceId: string, files: { media_file_id: string; size_bytes: number }[]): Promise<unknown>;
}

/** An empty list removes everything. Verify the response before changing even one copy. */
function checkSyncPlan(plan: OfflinePlanResponse, deviceId: string): void {
  const invalid = new Error("Prism returned an invalid offline plan for this device. Try Sync now again.");
  if (plan?.device_id !== deviceId || !Array.isArray(plan.files)) throw invalid;
  let remaining = plan.total_bytes;
  if (!Number.isSafeInteger(remaining) || remaining < 0) throw invalid;
  if (plan.budget_bytes != null && (!Number.isSafeInteger(plan.budget_bytes) || remaining > plan.budget_bytes)) {
    throw invalid;
  }

  const seen = new Set<string>();
  for (const file of plan.files) {
    if (
      typeof file?.media_file_id !== "string" || !file.media_file_id.trim() || seen.has(file.media_file_id) ||
      typeof file.item_id !== "string" || !file.item_id.trim() || typeof file.title !== "string" ||
      !Number.isSafeInteger(file.size_bytes) || file.size_bytes < 0 || file.size_bytes > remaining
    ) throw invalid;
    seen.add(file.media_file_id);
    remaining -= file.size_bytes;
  }
  if (remaining !== 0) throw invalid;
}

/** Fetches the plan, reconciles the vault with it and reports what the vault holds. */
export async function syncDevice(
  client: OfflineSyncClient,
  deviceId: string,
  vault: OfflineVaultAdapter,
  opts: { signal?: AbortSignal; onProgress?: (p: SyncProgress) => void } = {},
): Promise<SyncResult> {
  opts.signal?.throwIfAborted();
  const plan = await client.getOfflinePlan(deviceId);
  opts.signal?.throwIfAborted();
  checkSyncPlan(plan, deviceId);
  const result = await reconcile(plan.files, vault, opts);
  if (result.cancelled || opts.signal?.aborted) return result;
  await client.reportOfflineFiles(
    deviceId,
    result.held.map((h) => ({ media_file_id: h.mediaFileId, size_bytes: h.bytes })),
  );
  return result;
}

/** A small key-value store for the vault's manifest (localStorage in apps). */
export interface ManifestStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

interface ManifestEntry {
  mediaFileId: string;
  sourceObjectId: string;
  bytes: number;
}

/**
 * A vault over a platform's decrypted offline cache (desktop app, iOS, Android), which stores
 * files by source object. A manifest maps the plan's media files to cache entries. Downloads go
 * through a separate download request for each file: an encrypted S3 file comes with its key and is
 * decrypted into the cache. Any other delivery fails with a real error for that file, since the
 * native caches only take encrypted S3 objects today.
 */
export function platformVault(opts: {
  signal?: AbortSignal;
  manifestKey: string;
  store: ManifestStore;
  openDownload(request: OfflineDownloadRequest): Promise<{ delivery: string; stream_url: string; decryption?: S3DecryptionParamsDto | null }>;
  downloadDecrypted(presignedUrl: string, decryption: S3DecryptionParamsDto, signal?: AbortSignal): Promise<string>;
  copySizes?(sourceObjectIds: string[]): Promise<Record<string, number | null>>;
  removeCopy(sourceObjectId: string): Promise<void>;
}): OfflineVaultAdapter {
  const read = (): ManifestEntry[] => {
    try {
      const v = JSON.parse(opts.store.getItem(opts.manifestKey) ?? "[]") as unknown;
      return Array.isArray(v) ? (v as ManifestEntry[]) : [];
    } catch {
      return [];
    }
  };
  const write = (entries: ManifestEntry[]) => opts.store.setItem(opts.manifestKey, JSON.stringify(entries));
  return {
    async list() {
      const entries = read();
      if (!opts.copySizes || !entries.length) {
        return entries.map(({ mediaFileId, bytes }) => ({ mediaFileId, bytes }));
      }
      const sizes = await opts.copySizes([...new Set(entries.map((e) => e.sourceObjectId))]);
      opts.signal?.throwIfAborted();
      const present: ManifestEntry[] = [];
      for (const entry of entries) {
        const bytes = sizes[entry.sourceObjectId];
        if (bytes === null) continue;
        if (bytes == null || !Number.isSafeInteger(bytes) || bytes < 0) {
          throw new Error("Could not check downloaded files. Try Sync now again.");
        }
        present.push({ ...entry, bytes });
      }
      if (present.length !== entries.length) write(present);
      return present.map(({ mediaFileId, bytes }) => ({ mediaFileId, bytes }));
    },
    async download(file) {
      opts.signal?.throwIfAborted();
      const session = await opts.openDownload({ item_id: file.item_id, media_file_id: file.media_file_id });
      opts.signal?.throwIfAborted();
      if (session.delivery !== "s3_direct" || !session.decryption) {
        throw new Error(`"${file.title}" isn't on encrypted S3, and this device's offline vault only stores encrypted S3 files`);
      }
      if (session.decryption.plaintext_size_bytes !== file.size_bytes) {
        throw new Error("The file size changed. Try Sync now again.");
      }
      await opts.downloadDecrypted(session.stream_url, session.decryption, opts.signal);
      opts.signal?.throwIfAborted();
      const entry = { mediaFileId: file.media_file_id, sourceObjectId: session.decryption.source_object_id, bytes: file.size_bytes };
      write([...read().filter((e) => e.mediaFileId !== file.media_file_id), entry]);
      return { mediaFileId: entry.mediaFileId, bytes: entry.bytes };
    },
    async remove(mediaFileId) {
      opts.signal?.throwIfAborted();
      const entries = read();
      const entry = entries.find((e) => e.mediaFileId === mediaFileId);
      const remaining = entries.filter((e) => e.mediaFileId !== mediaFileId);
      if (entry && !remaining.some((e) => e.sourceObjectId === entry.sourceObjectId)) {
        await opts.removeCopy(entry.sourceObjectId);
        opts.signal?.throwIfAborted();
      }
      write(remaining);
    },
  };
}
