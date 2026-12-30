import { useEffect, useRef } from "react";
import type { QueryClient, QueryKey } from "@tanstack/react-query";
import type { MediaItemDetailDto, ProgressDto, ServerEvent } from "@prism/api-client";
import { invalidateMediaHomes, invalidateScanResults, invalidateStorage, queryKeys } from "./queries";

/**
 * Live updates from the worker's event socket. The socket carries only this session's events
 * (its user, profile and libraries), so each one can be applied as it is: progress is patched into
 * whatever is cached, other changes refresh only the queries they affect, and components that keep
 * their own state (annotations, the player's markers) subscribe with {@link useServerEvent}.
 */

type Listener = (event: ServerEvent) => void;
const listeners = new Set<Listener>();
const reconnectListeners = new Set<() => void>();

export function dispatchServerEvent(event: ServerEvent): void {
  for (const listener of [...listeners]) listener(event);
}

/** The socket came back after a drop: anything may have changed meanwhile. */
export function dispatchReconnected(): void {
  for (const listener of [...reconnectListeners]) listener();
}

export function onServerEvent(listener: Listener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Calls `listener` for every event while mounted; `onReconnect` after the socket comes back. */
export function useServerEvent(listener: Listener, onReconnect?: () => void): void {
  const ref = useRef({ listener, onReconnect });
  ref.current = { listener, onReconnect };
  useEffect(() => {
    const offEvent = onServerEvent((e) => ref.current.listener(e));
    const onBack = () => ref.current.onReconnect?.();
    reconnectListeners.add(onBack);
    return () => {
      offEvent();
      reconnectListeners.delete(onBack);
    };
  }, []);
}

type ProgressEvent = Extract<ServerEvent, { type: "progress_synced" }>;

/** Watch Home includes unfinished videos with a saved position, even without a visible series. */
function resumable(progress: Pick<ProgressDto, "position_ms" | "completed">) {
  return progress.position_ms > 0 && !progress.completed;
}

/** Shelves that list items by their progress. (Starting an episode takes it off Up Next.) */
const PROGRESS_SHELVES = new Set(["continue_watching", "continue_listening", "currently_reading"]);

export interface ProgressPatch {
  /** The item was in some cached query. */
  found: boolean;
  /** It was already on a progress shelf (Continue Watching and the like). */
  onShelf: boolean;
  /** The tabs it belongs to, from its cached copies. */
  tabs: Set<string>;
  /** Eligibility before patching, including titles outside the short Continue watching shelf. */
  wasResumable?: boolean;
}

/** `data` with the event's item carrying its new progress wherever it appears (unchanged parts are kept as they are). */
export function patchProgress(data: unknown, evt: ProgressEvent, patch: ProgressPatch, key?: string): unknown {
  if (Array.isArray(data)) {
    let changed = false;
    const out = data.map((v) => {
      const next = patchProgress(v, evt, patch, key);
      if (next !== v) changed = true;
      return next;
    });
    return changed ? out : data;
  }
  if (!data || typeof data !== "object") return data;
  const obj = data as Record<string, unknown>;
  if (obj.id === evt.item_id && "item_kind" in obj) {
    patch.found = true;
    if (key && PROGRESS_SHELVES.has(key)) patch.onShelf = true;
    if (typeof obj.client_tab === "string") patch.tabs.add(obj.client_tab);
    const prev = (obj.progress ?? null) as ProgressDto | null;
    if (obj.client_tab === "watch") {
      patch.wasResumable ||= prev ? resumable(prev) : key === "continue_watching";
    }
    const progress: ProgressDto = {
      play_count: 0,
      playback_rate: 1,
      ...prev,
      ...(evt.ebook_locator && { ebook_locator: evt.ebook_locator }),
      position_ms: evt.position_ms,
      percent_complete: evt.percent_complete,
      completed: evt.completed,
      last_played_at: new Date().toISOString(),
    };
    return { ...obj, progress };
  }
  let changed = false;
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(obj)) {
    const next = patchProgress(v, evt, patch, k);
    if (next !== v) changed = true;
    out[k] = next;
  }
  return changed ? out : data;
}

const HOME_BY_TAB: Record<string, readonly unknown[]> = {
  watch: queryKeys.watchHomeAll(),
  listen: queryKeys.listenHomeAll(),
  read: queryKeys.readHomeAll(),
};

/** Runs `run` once, `ms` from the first call in a burst (a scan announces files one by one). */
const due = new Map<string, ReturnType<typeof setTimeout>>();
function soon(key: string, run: () => void, ms = 1000): void {
  if (due.has(key)) return;
  due.set(
    key,
    setTimeout(() => {
      due.delete(key);
      run();
    }, ms),
  );
}

export function applyProgress(qc: QueryClient, evt: ProgressEvent): ProgressPatch {
  const patch: ProgressPatch = { found: false, onShelf: false, tabs: new Set() };
  const shows: QueryKey[] = [];
  for (const query of qc.getQueryCache().getAll()) {
    const data = query.state.data;
    if (data === undefined) continue;
    if (query.queryKey[0] === "item-detail" && (data as Partial<MediaItemDetailDto> | null)?.next_episode) shows.push(query.queryKey);
    const next = patchProgress(data, evt, patch);
    if (next !== data) qc.setQueryData(query.queryKey, next);
  }
  const watch = patch.tabs.has("watch");
  const watchChanged = watch && patch.wasResumable !== resumable(evt);
  const unknown = patch.tabs.size === 0 && !evt.ebook_locator;
  // Resetting to the beginning also takes a video off Continue watching.
  if (watchChanged || !patch.onShelf || evt.completed) {
    // A title outside the selected library can stay off the shelf or out of the cache entirely.
    // Remember the last refresh in this profile's cache instead of fetching on every player tick.
    if (watch || unknown) {
      const key = queryKeys.lastProgressRefresh();
      const last = qc.getQueryData<ProgressEvent>(key);
      if (!watchChanged && last?.item_id === evt.item_id && last.completed === evt.completed && resumable(last) === resumable(evt)) {
        return patch;
      }
      qc.setQueryData(key, evt);
    }
    const homes = patch.tabs.size > 0 ? [...patch.tabs].map((t) => HOME_BY_TAB[t]).filter(Boolean) : Object.values(HOME_BY_TAB);
    for (const queryKey of homes) void qc.invalidateQueries({ queryKey: queryKey as unknown[] });
    if (watchChanged || unknown) void qc.invalidateQueries({ queryKey: queryKeys.watchLibraries() });
    // The place in a show moves with it.
    for (const queryKey of shows) void qc.invalidateQueries({ queryKey });
  }
  return patch;
}

/** Updates the query cache for one event. */
export function applyServerEvent(qc: QueryClient, evt: ServerEvent): void {
  switch (evt.type) {
    case "progress_synced":
      applyProgress(qc, evt);
      break;
    case "item_identified":
      soon("homes", () => void invalidateMediaHomes(qc));
      soon("pending", () => void qc.invalidateQueries({ queryKey: queryKeys.pending() }));
      // A new episode, or an extra attached to the title on screen.
      soon("titles", () => {
        for (const key of ["item-detail", "item-children", "missing-episodes"]) void qc.invalidateQueries({ queryKey: [key] });
      });
      break;
    case "scan_progress":
      if (evt.completed) {
        soon("homes", () => void invalidateMediaHomes(qc));
        soon("storage", () => void invalidateStorage(qc));
      }
      soon("pending", () => void qc.invalidateQueries({ queryKey: queryKeys.pending() }));
      break;
    case "source_file_discovered":
    case "item_processing_updated":
      soon("pending", () => void qc.invalidateQueries({ queryKey: queryKeys.pending() }));
      break;
    case "markers_updated":
      void qc.invalidateQueries({ queryKey: queryKeys.itemDetail(evt.item_id) });
      break;
    case "playlist_changed":
      void qc.invalidateQueries({ queryKey: queryKeys.playlists() });
      void qc.invalidateQueries({ queryKey: queryKeys.playlist(evt.playlist_id) });
      soon("listen-home", () => void qc.invalidateQueries({ queryKey: queryKeys.listenHomeAll() }));
      break;
    case "jobs_changed":
      void qc.invalidateQueries({ queryKey: ["admin-activity"] });
      break;
    default:
      break;
  }
}

/** After a reconnect: refresh what events would have updated. */
export function catchUp(qc: QueryClient): void {
  qc.removeQueries({ queryKey: queryKeys.lastProgressRefresh() });
  void invalidateMediaHomes(qc);
  void invalidateScanResults(qc);
  void qc.invalidateQueries({ queryKey: queryKeys.playlists() });
}
