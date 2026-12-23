import type { QueryClient } from "@tanstack/react-query";
import type { ProgressDto, UpdateProgressRequest } from "@prism/api-client";
import { ProgressQueue, localProgressStorage, type FlushResult, type ProgressTarget } from "@prism/player";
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

const queue = new ProgressQueue(localProgressStorage(), (itemId, req) => prismClient.updateProgress(itemId, req));
let confirmed: (RememberedProfile & ProgressTarget) | null = null;
const profileListeners = new Set<() => void>();

export function onProgressProfile(listener: () => void) {
  profileListeners.add(listener);
  return () => { profileListeners.delete(listener); };
}

function targetFor({ serverUrl, userId, profileId }: RememberedProfile): ProgressTarget {
  return {
    owner: `${serverUrl}|${userId}|${profileId ?? "main"}`,
    profileKey: profileId ?? userId,
    signal: prismClient.profileSignal,
  };
}

/** The session's profile, as last learned from the worker (`null` = the main profile). */
export function rememberProgressProfile(profileId: string | null): void {
  const { serverUrl, user } = useAuthStore.getState();
  if (!user) return;
  const profile = { serverUrl, userId: user.id, profileId };
  confirmed = { ...profile, ...targetFor(profile) };
  for (const listener of profileListeners) listener();
  try {
    localStorage.setItem(PROFILE_KEY, JSON.stringify(profile));
  } catch {}
}

function progressTarget(): ProgressTarget | null {
  const { serverUrl, user } = useAuthStore.getState();
  if (!user) return null;
  const target = confirmedProgressTarget();
  if (target) return target;
  const known = readRemembered();
  const profileId = known && known.serverUrl === serverUrl && known.userId === user.id ? known.profileId : null;
  return targetFor({ serverUrl, userId: user.id, profileId });
}

/** Replay private writes only after the worker has confirmed this login's profile. */
export function confirmedProgressTarget(): ProgressTarget | null {
  const { serverUrl, user } = useAuthStore.getState();
  return confirmed && confirmed.signal === prismClient.profileSignal && !confirmed.signal.aborted
    && confirmed.serverUrl === serverUrl && confirmed.userId === user?.id ? confirmed : null;
}

export function progressOwner(): string | null {
  return progressTarget()?.owner ?? null;
}

function stillActive(target: ProgressTarget): boolean {
  return !target.signal.aborted && target.owner === progressOwner();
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
  const target = progressTarget();
  if (!target) return;
  for (const listener of savedListeners) listener(itemId, req.position_ms);
  void queue
    .write(target, itemId, req)
    .then((kept) => {
      if (kept?.stale && qc && stillActive(target)) adopt(qc, itemId, kept);
    })
    .catch(() => {
      // The worker refused it for good (the item is gone or no longer allowed): nothing to keep.
    });
}

/** Sends what was queued while offline. Runs on start, on reconnect and when the browser is back online. */
export async function replayProgress(qc: QueryClient): Promise<FlushResult | null> {
  const target = confirmedProgressTarget();
  if (!target || queue.pending(target.owner).length === 0) return null;
  const result = await queue.flush(target);
  if (!stillActive(target)) return null;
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
    ebook_locator: progress.ebook_locator,
  });
}
