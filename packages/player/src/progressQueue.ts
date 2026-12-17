import type { ProgressDto, UpdateProgressRequest } from "@prism/api-client";

/**
 * Progress writes that couldn't reach the worker (offline, worker down, signing back in), kept
 * with the time they were made on this device and sent again later. The worker keeps a write only
 * when it's newer than what it holds (by that device time), so a late replay never rewinds a
 * position another device moved on.
 *
 * Only the newest write per item is kept: an older one for the same item would be dropped by the
 * worker anyway. Each write belongs to an owner (server, user and profile), and a flush sends only
 * the owner's own, so a profile switch while offline never files one profile's progress under
 * another.
 */
export interface QueuedProgress {
  owner: string;
  itemId: string;
  /** Carries `client_updated_at`. */
  req: UpdateProgressRequest;
}

export interface ProgressQueueStorage {
  load(): QueuedProgress[];
  save(entries: QueuedProgress[]): void;
}

/** A queue kept in `localStorage` (or in memory where there's none). */
export function localProgressStorage(key = "prism_progress_queue_v1"): ProgressQueueStorage {
  let memory: QueuedProgress[] = [];
  const store = (): Storage | null => {
    try {
      return typeof localStorage === "undefined" ? null : localStorage;
    } catch {
      return null;
    }
  };
  return {
    load() {
      const s = store();
      if (!s) return memory;
      try {
        const parsed = JSON.parse(s.getItem(key) ?? "[]") as unknown;
        return Array.isArray(parsed) ? (parsed as QueuedProgress[]) : [];
      } catch {
        return [];
      }
    },
    save(entries) {
      const s = store();
      if (!s) {
        memory = entries;
        return;
      }
      try {
        if (entries.length) s.setItem(key, JSON.stringify(entries));
        else s.removeItem(key);
      } catch {
        memory = entries;
      }
    },
  };
}

export function memoryProgressStorage(initial: QueuedProgress[] = []): ProgressQueueStorage {
  let entries = initial;
  return {
    load: () => entries,
    save: (next) => {
      entries = next;
    },
  };
}

/**
 * Worth trying again later: no answer at all (offline, refused, timed out), the worker busy or
 * broken (5xx, 429, 408), or signed out for now (401, while the session refreshes). Anything else
 * (the item is gone, no longer allowed, a bad request) won't get better and is dropped.
 */
export function isRetryableProgressError(err: unknown): boolean {
  const status = (err as { status?: unknown } | null)?.status;
  if (typeof status !== "number") return true;
  return status === 401 || status === 408 || status === 429 || status >= 500;
}

export interface FlushResult {
  sent: number;
  dropped: number;
  /** Still queued: the worker was unreachable part way. */
  kept: number;
  /** Writes the worker answered with a newer position it already held. */
  stale: Array<{ itemId: string; progress: ProgressDto }>;
}

const time = (q: QueuedProgress) => Date.parse(q.req.client_updated_at ?? "") || 0;

export class ProgressQueue {
  private flushing: Promise<FlushResult> | null = null;

  constructor(
    private readonly storage: ProgressQueueStorage,
    private readonly send: (itemId: string, req: UpdateProgressRequest) => Promise<ProgressDto>,
    private readonly now: () => Date = () => new Date(),
  ) {}

  /** Queued writes, oldest first. */
  pending(owner?: string): QueuedProgress[] {
    return this.storage
      .load()
      .filter((q) => owner === undefined || q.owner === owner)
      .sort((a, b) => time(a) - time(b));
  }

  /**
   * Sends one write stamped with this device's time. When the worker can't be reached it's
   * queued and `null` comes back; a write the worker refuses for good is thrown.
   */
  async write(owner: string, itemId: string, req: UpdateProgressRequest): Promise<ProgressDto | null> {
    const stamped: UpdateProgressRequest = { ...req, client_updated_at: req.client_updated_at ?? this.now().toISOString() };
    try {
      const kept = await this.send(itemId, stamped);
      // Anything queued earlier for the item is older than what the worker now holds.
      this.remove({ owner, itemId, req: stamped });
      return kept;
    } catch (err) {
      if (!isRetryableProgressError(err)) throw err;
      this.enqueue({ owner, itemId, req: stamped });
      return null;
    }
  }

  enqueue(entry: QueuedProgress): void {
    const all = this.storage.load();
    const existing = all.find((q) => q.owner === entry.owner && q.itemId === entry.itemId);
    if (existing && time(existing) > time(entry)) return;
    this.storage.save([...all.filter((q) => q !== existing), entry]);
  }

  /** Sends `owner`'s queued writes, oldest first, stopping while the worker is unreachable. */
  flush(owner: string): Promise<FlushResult> {
    // One flush at a time: a reconnect and an `online` event often arrive together.
    if (!this.flushing) {
      this.flushing = this.run(owner).finally(() => {
        this.flushing = null;
      });
    }
    return this.flushing;
  }

  private async run(owner: string): Promise<FlushResult> {
    const result: FlushResult = { sent: 0, dropped: 0, kept: 0, stale: [] };
    const mine = this.pending(owner);
    for (const [i, entry] of mine.entries()) {
      try {
        const progress = await this.send(entry.itemId, entry.req);
        result.sent++;
        if (progress.stale) result.stale.push({ itemId: entry.itemId, progress });
      } catch (err) {
        if (isRetryableProgressError(err)) {
          result.kept = mine.length - i;
          break;
        }
        result.dropped++;
      }
      this.remove(entry);
    }
    return result;
  }

  private remove(entry: QueuedProgress): void {
    // A newer write for the item may have been queued while this one was in flight; keep it.
    this.storage.save(
      this.storage.load().filter((q) => !(q.owner === entry.owner && q.itemId === entry.itemId && time(q) <= time(entry))),
    );
  }
}
