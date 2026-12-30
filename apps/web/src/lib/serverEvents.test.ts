import { afterEach, describe, expect, it, vi } from "vitest";
import { QueryClient } from "@tanstack/react-query";

vi.mock("./store", () => ({ prismClient: {} }));

import { queryKeys } from "./queries";
import { applyProgress, applyServerEvent, catchUp, dispatchServerEvent, onServerEvent } from "./serverEvents";

const item = (id: string, tab = "watch", progress: unknown = null) => ({
  id,
  item_kind: "movie",
  client_tab: tab,
  title: id,
  progress,
});

const progressEvent = (item_id: string, position_ms: number, completed = false) =>
  ({ type: "progress_synced", user_id: "u", item_id, position_ms, percent_complete: 0.5, completed }) as const;

describe("applyProgress", () => {
  afterEach(() => vi.useRealTimers());

  it("patches the item wherever it is cached and keeps everything else as it was", () => {
    const qc = new QueryClient();
    const other = item("b");
    const home = { continue_watching: [item("a", "watch", { position_ms: 10, percent_complete: 0.1, completed: false, play_count: 1, playback_rate: 1 })], recent_movies: [other] };
    qc.setQueryData(queryKeys.watchHome(null), home);
    qc.setQueryData(queryKeys.itemDetail("a"), item("a"));
    const invalidate = vi.spyOn(qc, "invalidateQueries");

    const patch = applyProgress(qc, progressEvent("a", 5000));

    const nextHome = qc.getQueryData<typeof home>(queryKeys.watchHome(null))!;
    expect(nextHome.continue_watching[0]!.progress).toMatchObject({ position_ms: 5000, percent_complete: 0.5, play_count: 1 });
    expect(nextHome.recent_movies).toBe(home.recent_movies);
    expect(nextHome.recent_movies[0]).toBe(other);
    expect(qc.getQueryData<ReturnType<typeof item>>(queryKeys.itemDetail("a"))!.progress).toMatchObject({ position_ms: 5000, play_count: 0 });
    expect(patch).toMatchObject({ found: true, onShelf: true });
    // Already on Continue Watching and not finished: nothing to refetch.
    expect(invalidate).not.toHaveBeenCalled();
  });

  it("updates saved pages on already-open shelves and keeps them for events from older workers", () => {
    const qc = new QueryClient();
    const key = queryKeys.readHome(null);
    const book = item("book", "read", { ebook_locator: { page_number: 1 } });
    const home = { currently_reading: [book], all_books: [book] };
    qc.setQueryData(key, home);
    const locator = { page_number: 3, total_pages: 10, scroll_pct: 0.24 };
    applyProgress(qc, { ...progressEvent("book", 0), ebook_locator: locator });
    applyProgress(qc, progressEvent("book", 0));
    for (const rows of Object.values(qc.getQueryData<typeof home>(key)!)) {
      expect(rows[0]?.progress).toMatchObject({ ebook_locator: locator });
    }
    expect(qc.getQueryState(key)?.isInvalidated).toBe(false);
  });

  it("refreshes library choices only for Watch progress", () => {
    const qc = new QueryClient();
    qc.setQueryData(queryKeys.listenHome(null), { continue_listening: [], recent_tracks: [item("t", "listen")] });
    const invalidate = vi.spyOn(qc, "invalidateQueries");
    applyProgress(qc, progressEvent("t", 1000));
    expect(invalidate.mock.calls.map((c) => c[0]?.queryKey)).toEqual([queryKeys.listenHomeAll()]);

    invalidate.mockClear();
    qc.setQueryData(queryKeys.watchHome(null), { continue_watching: [item("m")] });
    applyProgress(qc, progressEvent("m", 9000, true));
    expect(invalidate.mock.calls.map((c) => c[0]?.queryKey)).toEqual([queryKeys.watchHomeAll(), queryKeys.watchLibraries()]);
  });

  it("moves a started episode off Up Next, and a show's page on when one finishes", () => {
    const qc = new QueryClient();
    const next = { ...item("e2"), item_kind: "episode" };
    qc.setQueryData(queryKeys.watchHome(null), { continue_watching: [], up_next: [next] });
    qc.setQueryData(queryKeys.itemDetail("show"), { summary: item("show"), next_episode: next });
    qc.setQueryData(queryKeys.itemDetail("film"), { summary: item("film"), next_episode: null });
    const invalidate = vi.spyOn(qc, "invalidateQueries");
    const refetched = () => invalidate.mock.calls.map((c) => c[0]?.queryKey);
    applyProgress(qc, progressEvent("e2", 1000));
    expect(refetched()).toEqual([queryKeys.watchHomeAll(), queryKeys.watchLibraries(), queryKeys.itemDetail("show")]);

    // Under way, it only patches; finished, both move on.
    invalidate.mockClear();
    qc.setQueryData(queryKeys.watchHome(null), { continue_watching: [next], up_next: [] });
    applyProgress(qc, progressEvent("e2", 2000));
    expect(refetched()).toEqual([]);
    applyProgress(qc, progressEvent("e2", 9000, true));
    expect(refetched()).toEqual([queryKeys.watchHomeAll(), queryKeys.watchLibraries(), queryKeys.itemDetail("show")]);
  });

  it("refreshes Watch Home and its picker on reset without touching other library lists", () => {
    const qc = new QueryClient();
    const watch = queryKeys.browseLibraries("watch", "worker", "user", "kid");
    const untouched = [
      queryKeys.libraries(), queryKeys.uploadTargets(), queryKeys.admin.libraryStats(),
      queryKeys.browseLibraries("shows", "worker", "user", "kid"),
      queryKeys.browseLibraries("movies", "worker", "user", "kid"),
      queryKeys.browseLibraries("listen", "worker", "user", "kid"),
      queryKeys.browseLibraries("read", "worker", "user", "kid"),
    ];
    for (const key of [watch, ...untouched]) qc.setQueryData(key, []);
    const home = queryKeys.watchHome("library");
    qc.setQueryData(home, { continue_watching: [item("e", "watch", { position_ms: 5000, completed: false })] });
    applyProgress(qc, progressEvent("e", 0));
    for (const key of [home, watch]) expect(qc.getQueryState(key)?.isInvalidated).toBe(true);
    for (const key of untouched) expect(qc.getQueryState(key)?.isInvalidated).toBe(false);
  });

  it("uses cached progress outside Continue watching and avoids repeated home and picker refreshes", () => {
    const qc = new QueryClient();
    qc.setQueryData(queryKeys.itemDetail("e"), { summary: item("e") });
    const invalidate = vi.spyOn(qc, "invalidateQueries");
    const refreshed = () => invalidate.mock.calls.map(([filter]) => filter?.queryKey);
    const expected = [queryKeys.watchHomeAll(), queryKeys.watchLibraries()];
    applyProgress(qc, progressEvent("e", 1));
    applyProgress(qc, progressEvent("e", 5000));
    expect(refreshed()).toEqual(expected);
    invalidate.mockClear();
    applyProgress(qc, progressEvent("e", 9000, true));
    applyProgress(qc, progressEvent("e", 9500, true));
    expect(refreshed()).toEqual(expected);
    invalidate.mockClear();
    applyProgress(qc, progressEvent("e", 500));
    expect(refreshed()).toEqual(expected);
  });

  it("refreshes unknown items on transitions, not each tick, and forgets old ticks on reconnect", () => {
    const qc = new QueryClient();
    const invalidate = vi.spyOn(qc, "invalidateQueries");
    const expected = [queryKeys.watchHomeAll(), queryKeys.listenHomeAll(), queryKeys.readHomeAll(), queryKeys.watchLibraries()];
    const refreshed = () => invalidate.mock.calls.map(([filter]) => filter?.queryKey);
    applyProgress(qc, progressEvent("unknown", 1));
    applyProgress(qc, progressEvent("unknown", 5000));
    expect(refreshed()).toEqual(expected);
    invalidate.mockClear();
    applyProgress(qc, progressEvent("unknown", 0));
    expect(refreshed()).toEqual(expected);
    catchUp(qc);
    invalidate.mockClear();
    applyProgress(qc, progressEvent("unknown", 0));
    expect(refreshed()).toEqual(expected);
  });
});

describe("applyServerEvent", () => {
  it("coalesces a scan's burst of file events into one Pending refresh", async () => {
    vi.useFakeTimers();
    const qc = new QueryClient();
    const invalidate = vi.spyOn(qc, "invalidateQueries");
    for (let i = 0; i < 50; i++) {
      applyServerEvent(qc, { type: "source_file_discovered", source_id: "s", source_object_id: `o${i}`, filename: "f", relative_path: "f" });
    }
    expect(invalidate).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1000);
    expect(invalidate.mock.calls.map((c) => c[0]?.queryKey)).toEqual([queryKeys.pending()]);
    vi.useRealTimers();
  });

  it("refreshes Pending again when filing finishes after the title refresh", async () => {
    vi.useFakeTimers();
    try {
      const qc = new QueryClient();
      const invalidate = vi.spyOn(qc, "invalidateQueries");
      applyServerEvent(qc, { type: "item_identified", item_id: "track", library_id: "music", title: "Arrival" });
      await vi.advanceTimersByTimeAsync(1000);
      expect(invalidate).toHaveBeenCalledWith({ queryKey: queryKeys.pending() });
      invalidate.mockClear();
      applyServerEvent(qc, { type: "item_processing_updated", source_object_id: "song", state: "ready" });
      await vi.advanceTimersByTimeAsync(1000);
      expect(invalidate.mock.calls.map(([filter]) => filter?.queryKey)).toEqual([queryKeys.pending()]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("refreshes storage once even when identification and multiple scans finish together", async () => {
    vi.useFakeTimers();
    const qc = new QueryClient();
    const invalidate = vi.spyOn(qc, "invalidateQueries");
    applyServerEvent(qc, { type: "item_identified", item_id: "track", library_id: "music", title: "Arrival" });
    for (const source_id of ["folder", "bucket"]) {
      applyServerEvent(qc, { type: "scan_progress", source_id, discovered_count: 0, completed: true });
    }
    await vi.advanceTimersByTimeAsync(1000);
    const keys = invalidate.mock.calls.map(([filter]) => filter?.queryKey);
    for (const key of [queryKeys.admin.sources(), queryKeys.admin.libraryStats(), queryKeys.pending(), queryKeys.listenHomeAll()]) {
      expect(keys.filter((entry) => entry?.[0] === key[0])).toEqual([key]);
    }
    vi.useRealTimers();
  });

  it("refreshes a changed playlist", () => {
    const qc = new QueryClient();
    const invalidate = vi.spyOn(qc, "invalidateQueries");
    applyServerEvent(qc, { type: "playlist_changed", playlist_id: "p1" });
    expect(invalidate.mock.calls.map((c) => c[0]?.queryKey)).toEqual([queryKeys.playlists(), queryKeys.playlist("p1")]);
  });
});

describe("listeners", () => {
  it("hands every event to subscribers until they leave", () => {
    const seen: string[] = [];
    const off = onServerEvent((e) => seen.push(e.type));
    dispatchServerEvent({ type: "jobs_changed" });
    off();
    dispatchServerEvent({ type: "jobs_changed" });
    expect(seen).toEqual(["jobs_changed"]);
  });
});
