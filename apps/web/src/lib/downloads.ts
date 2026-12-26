import {
  PrismApiError,
  type ComicManifestResponse,
  type CreatePlaybackSessionRequest,
  type MediaItemDetailDto,
  type PlaybackSessionResponse,
  type S3DecryptionParamsDto,
  type UpdateProgressRequest,
} from "@prism/api-client";
import type { NativeVaultEntry } from "@prism/player";
import { randomId } from "./ids";
import { onProgressSaved, progressOwner } from "./progressOwner";
import { prismClient, useAuthStore } from "./store";
import { unreachable } from "./workerStream";

/**
 * What this device holds offline. The apps keep the files themselves; this remembers enough about
 * each title to list, open and resume it when the worker can't be reached. Records belong to the
 * server, user and profile that downloaded them.
 */
export interface Download {
  owner: string;
  itemId: string;
  detail: MediaItemDetailDto;
  /** Its show and number, album or author. */
  subtitle?: string | null;
  files: NativeVaultEntry[];
  comic?: ComicManifestResponse;
  // WebKit can reject a Blob in IndexedDB, aborting the title's entire transaction.
  // Existing downloads can still have a Blob from an earlier build.
  cover?: Blob | { bytes: ArrayBuffer; type: string };
  savedAt: number;
}

/** How long a title that is here waits for the worker. On another network it may never answer. */
const PATIENCE_MS = 4000;
/** Details can change on the worker: a new cover, a corrected title. */
const DETAILS_FRESH_MS = 24 * 3600_000;

const owned = () => {
  const owner = progressOwner();
  return owner && `${useAuthStore.getState().workerId ?? "worker"}|${owner}`;
};

function database(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open("prism-downloads", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("titles", { keyPath: ["owner", "itemId"] });
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
  });
}

async function titles<T>(mode: IDBTransactionMode, work: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const db = await database();
  try {
    return await new Promise<T>((resolve, reject) => {
      const transaction = db.transaction("titles", mode);
      const request = work(transaction.objectStore("titles"));
      transaction.oncomplete = () => resolve(request.result);
      transaction.onabort = () => reject(transaction.error);
    });
  } finally {
    db.close();
  }
}

/** Browsers have no vault, so nothing is ever here. */
const hasVault = () => Boolean(window.__PRISM_PLATFORM__?.downloadOfflineDecrypted);

export async function listDownloads(): Promise<Download[]> {
  const owner = owned();
  if (!owner || !hasVault()) return [];
  return titles<Download[]>("readonly", (store) => store.getAll(IDBKeyRange.bound([owner], [owner, []])));
}

async function findDownload(itemId: string): Promise<Download | undefined> {
  const owner = owned();
  if (!owner || !hasVault()) return undefined;
  return titles<Download | undefined>("readonly", (store) => store.get([owner, itemId])).catch(() => undefined);
}

/** Matches the records with the files on this device. Needs the worker for titles that are new. */
export async function rememberDownloads(deviceId: string, held: NativeVaultEntry[], signal: AbortSignal): Promise<void> {
  const owner = owned();
  if (!owner) return;
  const known = new Map((await listDownloads()).map((entry) => [entry.itemId, entry]));
  const byFile = new Map([...known.values()].flatMap((entry) => entry.files.map((file) => [file.mediaFileId, entry.itemId])));
  const subtitles = new Map<string, string | null | undefined>();
  if (held.some((file) => !byFile.has(file.mediaFileId))) {
    const plan = await prismClient.getOfflinePlan(deviceId);
    signal.throwIfAborted();
    for (const file of plan.files) {
      byFile.set(file.media_file_id, file.item_id);
      subtitles.set(file.item_id, file.subtitle);
    }
  }
  const holding = new Map<string, NativeVaultEntry[]>();
  for (const file of held) {
    const itemId = byFile.get(file.mediaFileId);
    if (itemId) holding.set(itemId, [...(holding.get(itemId) ?? []), file]);
  }
  for (const itemId of known.keys()) {
    if (!holding.has(itemId)) await titles("readwrite", (store) => store.delete([owner, itemId]));
  }
  for (const [itemId, files] of holding) {
    const before = known.get(itemId);
    const same = before && JSON.stringify(before.files) === JSON.stringify(files);
    if (same && Date.now() - before.savedAt < DETAILS_FRESH_MS && (!isComic(before.detail) || before.comic)) continue;
    const detail = await prismClient.getItemDetail(itemId);
    const poster = detail.summary.poster_artifact_id;
    const [art, comic] = await Promise.all([
      poster ? cover(poster).catch(() => before?.cover) : undefined,
      isComic(detail) ? prismClient.getComicManifest(itemId).catch(() => before?.comic) : undefined,
    ]);
    signal.throwIfAborted();
    if (owner !== owned()) return;
    await titles("readwrite", (store) => store.put({
      owner, itemId, detail, subtitle: subtitles.get(itemId) ?? before?.subtitle, files, cover: art, comic, savedAt: Date.now(),
    } satisfies Download));
  }
}

async function cover(artifactId: string) {
  const response = await fetch(prismClient.absoluteUrl(`/api/v1/artifacts/${artifactId}`));
  if (!response.ok) throw new Error("No cover");
  return { bytes: await response.arrayBuffer(), type: response.headers.get("Content-Type") ?? "" };
}

/** Signing out also empties the apps' vaults. */
export async function forgetDownloads(): Promise<void> {
  if (hasVault()) await titles("readwrite", (store) => store.clear());
}

let saving = Promise.resolve();

/** Resume points move on while the worker is away. It gets them later from the progress queue. */
export function keepPlaces(): () => void {
  return onProgressSaved((itemId, _positionMs, progress) => keepPlace(itemId, progress));
}

function keepPlace(itemId: string, progress: UpdateProgressRequest): void {
  saving = saving.then(async () => {
    const entry = await findDownload(itemId);
    if (!entry) return;
    entry.detail.summary.progress = {
      ...entry.detail.summary.progress,
      completed: progress.completed ?? progress.percent_complete >= 1,
      ebook_locator: progress.ebook_locator ?? null,
      last_played_at: new Date().toISOString(),
      percent_complete: progress.percent_complete,
      play_count: entry.detail.summary.progress?.play_count ?? 0,
      playback_rate: progress.playback_rate ?? 1,
      position_ms: progress.position_ms,
    };
    await titles("readwrite", (store) => store.put(entry));
  }).catch(() => undefined);
}

class WorkerTooSlow extends Error {}

const workerAway = (error: unknown) =>
  error instanceof WorkerTooSlow || error instanceof TypeError ||
  (error instanceof PrismApiError && unreachable(error.status));

/** Asks the worker. If it can't be reached and the title is on this device, answers from there. */
async function orHere<T>(itemId: string, asked: Promise<T>, here: (entry: Download) => T | null): Promise<T> {
  asked.catch(() => undefined);
  const entry = await findDownload(itemId);
  const local = entry && here(entry);
  if (!local) return asked;
  let timer: number | undefined;
  const slow = new Promise<never>((_, reject) => {
    timer = window.setTimeout(() => reject(new WorkerTooSlow()), PATIENCE_MS);
  });
  try {
    return await Promise.race([asked, slow]);
  } catch (error) {
    if (workerAway(error)) return local;
    throw error;
  } finally {
    window.clearTimeout(timer);
  }
}

export function itemDetail(itemId: string): Promise<MediaItemDetailDto> {
  return orHere(itemId, prismClient.getItemDetail(itemId), (entry) => entry.detail);
}

/** For extras a downloaded title can do without, such as its loudness. */
export function extra<T>(itemId: string, asked: Promise<T>): Promise<T | null> {
  return orHere<{ value: T | null }>(itemId, asked.then((value) => ({ value })), () => ({ value: null }))
    .then(({ value }) => value, () => null);
}

const isComic = (detail: MediaItemDetailDto) =>
  detail.files.some((file) => ["cbz", "cbr", "cb7"].includes(file.container ?? ""));

type ReaderManifest = ComicManifestResponse & { localSession?: PlaybackSessionResponse };

export function comicManifest(itemId: string): Promise<ReaderManifest> {
  return orHere<ReaderManifest>(itemId, prismClient.getComicManifest(itemId), (entry) => {
    const { comic } = entry;
    const copy = comic && copyFor(entry, comic.media_file_id);
    if (!comic || !copy) return null;
    // The worker packages RAR and 7z as ZIP. A reconnect here mustn't swap in the original.
    const page = entry.detail.summary.progress?.ebook_locator?.page_number;
    return {
      ...comic, format: "zip", delivery: "client_ranged", localSession: localSession(entry, copy),
      progress_page: page ? page - 1 : comic.progress_page,
    };
  });
}

/** The apps' loopback players look for the file on this device first, so it needs no address or key. */
function hereAs({ sourceObjectId, bytes }: NativeVaultEntry): S3DecryptionParamsDto {
  return {
    source_object_id: sourceObjectId, cipher_suite: "aes256_gcm_v1", chunk_size_bytes: 65_536,
    plaintext_size_bytes: bytes, ciphertext_size_bytes: bytes, file_salt_b64: "", file_key_b64: "",
  };
}

function copyFor(entry: Download, fileId: string | null | undefined): NativeVaultEntry | undefined {
  if (fileId) return entry.files.find((file) => file.mediaFileId === fileId);
  const order = entry.detail.files.map((file) => file.id);
  return [...entry.files].sort((a, b) => order.indexOf(a.mediaFileId) - order.indexOf(b.mediaFileId))[0];
}

function localSession(download: Download, copy: NativeVaultEntry): PlaybackSessionResponse {
  // A book in several files gives each one's length in its chapters.
  const part = download.detail.chapters?.filter((chapter) => chapter.media_file_id === copy.mediaFileId) ?? [];
  const length = part.reduce((total, chapter) => total + chapter.end_ms - chapter.start_ms, 0);
  return {
    session_id: randomId(), media_file_id: copy.mediaFileId, delivery: "s3_direct", stream_url: "",
    decision_reason: "playing the copy on this device", decryption: hereAs(copy), subtitles: [],
    duration_ms: length || (download.detail.summary.duration_ms ?? null),
  };
}

/** Opens a title with the worker, or from this device's copy when the worker is away. */
export async function openSession(request: CreatePlaybackSessionRequest): Promise<PlaybackSessionResponse> {
  const entry = await findDownload(request.item_id);
  const session = await orHere(request.item_id, prismClient.createPlaybackSession(request), (download): PlaybackSessionResponse | null => {
    const copy = copyFor(download, request.media_file_id);
    return copy ? localSession(download, copy) : null;
  });
  // The original plays as it is, so read the copy here instead of streaming it.
  const copy = entry && session.delivery === "worker_stream" && copyFor(entry, session.media_file_id);
  return copy ? { ...session, delivery: "s3_direct", stream_url: "", decryption: hereAs(copy) } : session;
}
