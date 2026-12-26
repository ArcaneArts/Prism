import type { QueryClient } from "@tanstack/react-query";
import type { ProgressDto, UpdateProgressRequest } from "@prism/api-client";
import { ProgressQueue, localProgressStorage, type FlushResult, type ProgressTarget } from "@prism/player";
import { announceProgress, confirmedProgressTarget, progressOwner, progressTarget } from "./progressOwner";
import { invalidateMediaHomes } from "./queries";
import { applyProgress } from "./serverEvents";
import { prismClient, useAuthStore } from "./store";

/**
 * Every progress write from the players and readers goes through here. Each is stamped with this
 * device's time; one that can't reach the worker (offline with downloaded media, the worker
 * restarting) is queued and sent again when the connection is back. The worker keeps only writes
 * newer than what it holds, so a late replay never rewinds another device.
 */
export {
  confirmedProgressTarget, lastKnownProfile, onProgressProfile, onProgressSaved, progressOwner, rememberProgressProfile,
} from "./progressOwner";

const queue = new ProgressQueue(localProgressStorage(), (itemId, req) => prismClient.updateProgress(itemId, req));

function stillActive(target: ProgressTarget): boolean {
  return !target.signal.aborted && target.owner === progressOwner();
}

/** Fire and forget: the players report every few seconds and never wait on it. */
export function saveProgress(itemId: string, req: UpdateProgressRequest, qc?: QueryClient): void {
  const target = progressTarget();
  if (!target) return;
  announceProgress(itemId, req);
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
