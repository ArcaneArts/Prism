import type { UpdateProgressRequest } from "@prism/api-client";
import type { ProgressTarget } from "@prism/player";
import { prismClient, useAuthStore } from "./store";

/**
 * Whose progress this is. Writes that wait for the worker, and downloads, are filed under the
 * server, user and profile that made them. The profile is remembered across launches, because an
 * offline cold start can't ask the worker which profile the session is on.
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

export function progressTarget(): ProgressTarget | null {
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

/** The profile this login was last on, for a start without the worker. `null` is the main profile. */
export function lastKnownProfile(): string | null {
  const { serverUrl, user } = useAuthStore.getState();
  const known = readRemembered();
  return known && known.serverUrl === serverUrl && known.userId === user?.id ? known.profileId : null;
}

export function progressOwner(): string | null {
  return progressTarget()?.owner ?? null;
}

type SavedListener = (itemId: string, positionMs: number, progress: UpdateProgressRequest) => void;
const savedListeners = new Set<SavedListener>();

/** Hears every position the players save (resume on launch keeps the open video's). */
export function onProgressSaved(listener: SavedListener): () => void {
  savedListeners.add(listener);
  return () => savedListeners.delete(listener);
}

export function announceProgress(itemId: string, req: UpdateProgressRequest): void {
  for (const listener of savedListeners) listener(itemId, req.position_ms, req);
}
