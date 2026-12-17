import type { QueryClient } from "@tanstack/react-query";
import type { ProgressDto, UpdateProgressRequest } from "@prism/api-client";
import { ProgressQueue, localProgressStorage, type FlushResult } from "@prism/player";
import { invalidateMediaHomes } from "./queries";
import { applyProgress } from "./serverEvents";
import { prismClient, useAuthStore } from "./store";

/**
 * Every progress write from the players and readers goes through here. Each is stamped with this
 * device's time; one that can't reach the worker (offline with downloaded media, the worker
 * restarting) is queued and sent again when the connection is back. The worker keeps only writes
 * newer than what it holds, so a late replay never rewinds another device.
 *
 * Queued writes are filed under the server, user and profile that made them. The profile is
 * remembered across launches, because an offline cold start can't ask the worker which profile
 * the session is on.
 */

const PROFILE_KEY = "prism_progress_profile_v1";

interface RememberedProfile {
  serverUrl: string;
  userId: string;
  profileId: string | null;
}

function readRemembered(): RememberedProfile | null {
  try {
    return JSON.parse(localStorage.getItem(PROFILE_KEY) ?? "null") as RememberedProfile | null;
  } catch {
    return null;
  }
}

let queue = new ProgressQueue(localProgressStorage(), (itemId, req) => prismClient.updateProgress(itemId, req));

/** Tests: a queue over other storage or another sender. */
export function setProgressQueueForTests(next: ProgressQueue): void {
  queue = next;
}

/** The session's profile, as last learned from the worker (`null` = the main profile). */
export function rememberProgressProfile(profileId: string | null): void {
  const { serverUrl, user } = useAuthStore.getState();
  if (!user) return;
  try {
    localStorage.setItem(PROFILE_KEY, JSON.stringify({ serverUrl, userId: user.id, profileId }));
  } catch {
    // Storage full or blocked: writes are filed under the main profile's owner below.
  }
}

/** Who queued writes belong to, or `null` when signed out. */
export function progressOwner(): string | null {
  const { serverUrl, user } = useAuthStore.getState();
  if (!user) return null;
  const known = readRemembered();
  const profile = known && known.serverUrl === serverUrl && known.userId === user.id ? known.profileId : null;
  return `${serverUrl}|${user.id}|${profile ?? "main"}`;
}

type SavedListener = (itemId: string, positionMs: number) => void;
const savedListeners = new Set<SavedListener>();

/** Hears every position the players save (resume on launch keeps the open video's). */
export function onProgressSaved(listener: SavedListener): () => void {
  savedListeners.add(listener);
  return () => savedListeners.delete(listener);
}

/** Fire and forget: the players report every few seconds and never wait on it. */
export function saveProgress(itemId: string, req: UpdateProgressRequest, qc?: QueryClient): void {
  const owner = progressOwner();
  if (!owner) return;
  for (const listener of savedListeners) listener(itemId, req.position_ms);
  void queue
    .write(owner, itemId, req)
    .then((kept) => {
      if (kept?.stale && qc) adopt(qc, itemId, kept);
    })
    .catch(() => {
      // The worker refused it for good (the item is gone or no longer allowed): nothing to keep.
    });
}

/** Sends what was queued while offline. Runs on start, on reconnect and when the browser is back online. */
export async function replayProgress(qc: QueryClient): Promise<FlushResult | null> {
  const owner = progressOwner();
  if (!owner || queue.pending(owner).length === 0) return null;
  const result = await queue.flush(owner);
  for (const { itemId, progress } of result.stale) adopt(qc, itemId, progress);
  if (result.sent > 0) void invalidateMediaHomes(qc, false);
  return result;
}

/** The worker held a newer position than a write we sent: show that one, as if it had just synced. */
function adopt(qc: QueryClient, itemId: string, progress: ProgressDto): void {
  const user = useAuthStore.getState().user;
  if (!user) return;
  applyProgress(qc, {
    type: "progress_synced",
    user_id: user.id,
    item_id: itemId,
    position_ms: progress.position_ms,
    percent_complete: progress.percent_complete,
    completed: progress.completed,
  });
}
