import { useCallback } from "react";
import {
  queryOptions,
  skipToken,
  useMutation,
  useQuery,
  useInfiniteQuery,
  useQueryClient,
  type InfiniteData,
  type QueryClient,
  type QueryKey,
  type UseMutationOptions,
} from "@tanstack/react-query";
import { errorText, toast } from "@prism/ui";
import type {
  ArtistSummaryDto,
  BookFormat,
  ControlPlayerRequest,
  DashboardRange,
  GenreSummaryDto,
  LibraryBrowseScope,
  ListPage,
  ListenItemKind,
  MediaItemSummaryDto,
  MovieBrowseParams,
  WatchItemKind,
} from "@prism/api-client";
import { itemDetail } from "./downloads";
import { progressOwner } from "./progressOwner";
import { prismClient, useAuthStore } from "./store";

/**
 * Single source of truth for TanStack Query keys across the web/desktop/mobile UI.
 * Screens should import hooks or `queryKeys` from `lib/queries` rather than writing raw
 * string keys inline.
 */
export const queryKeys = {
  serverInfo: (serverUrl: string) => ["server-info", serverUrl] as const,
  libraries: () => ["libraries"] as const,
  browseLibrariesAll: () => ["libraries", "browse"] as const,
  watchLibraries: () => ["libraries", "browse", "watch"] as const,
  browseLibraries: (scope: LibraryBrowseScope | null, server: string, user: string | undefined, profile: string | null) =>
    ["libraries", "browse", scope, server, user, profile] as const,
  uploadTargets: () => ["libraries", "upload-targets"] as const,

  watchHomeAll: () => ["watch-home"] as const,
  watchHome: (libraryId: string | null) => ["watch-home", libraryId] as const,
  lastProgressRefresh: () => ["last-progress-refresh"] as const,

  listenHomeAll: () => ["listen-home"] as const,
  listenHome: (libraryId: string | null) => ["listen-home", libraryId] as const,
  artist: (name: string, libraryId: string | null) => ["artist", name.trim().toLowerCase(), libraryId] as const,

  readHomeAll: () => ["read-home"] as const,
  readHome: (libraryId: string | null) => ["read-home", libraryId] as const,

  // The full lists, loaded in pages. Apart from the homes: playing something changes a home's
  // shelves, never which titles a list holds, so it doesn't fetch every loaded page again.
  lists: () => ["lists"] as const,
  watchItems: (kind: WatchItemKind, libraryId: string | null) => ["lists", "watch", kind, libraryId] as const,
  listenArtists: (libraryId: string | null) => ["lists", "artists", libraryId] as const,
  listenGenres: (libraryId: string | null) => ["lists", "genres", libraryId] as const,
  listenItems: (kind: ListenItemKind, genre: string | null, libraryId: string | null) =>
    ["lists", "listen", kind, genre?.toLowerCase() ?? null, libraryId] as const,
  podcastEpisodes: (show: string) => ["lists", "podcast-episodes", show.toLowerCase()] as const,
  booksAll: () => ["lists", "books"] as const,
  books: (format: BookFormat | null, libraryId: string | null) => ["lists", "books", format, libraryId] as const,
  allTitles: (kind: "series" | "audiobook") => ["lists", "all", kind] as const,

  pending: () => ["pending"] as const,
  search: (q: string, tab: string | null) => ["search", q.trim().toLowerCase(), tab] as const,
  trickplay: (server: string, user: string | undefined, profile: string | null, vtt: string | null, sprite: string | null) =>
    ["trickplay", server, user, profile, vtt, sprite] as const,
  itemDetail: (id: string | null | undefined) => ["item-detail", id] as const,
  itemChildren: (id: string | null | undefined) => ["item-children", id] as const,
  missingEpisodes: (id: string | null | undefined) => ["missing-episodes", id] as const,
  collection: (id: string) => ["collection", id] as const,
  collections: () => ["collections"] as const,

  playlists: () => ["playlists"] as const,
  playlist: (id: string) => ["playlist", id] as const,
  listeningStats: (range: "week" | "month" | "year" | "all") => ["listening-stats", range] as const,
  playHistory: () => ["play-history"] as const,

  bookshelves: () => ["bookshelves"] as const,
  bookshelfAll: () => ["bookshelf"] as const,
  bookshelf: (id: string | null) => ["bookshelf", id] as const,
  readingGoals: () => ["reading-goals"] as const,
  seriesProgress: () => ["series-progress"] as const,
  offlineDevices: () => ["offline-devices"] as const,
  offlinePlan: (deviceId: string | null) => ["offline-plan", deviceId] as const,
  downloads: () => ["downloads", progressOwner()] as const,

  playbackPreferences: () => ["playback-preferences"] as const,
  identifySuggestions: (sourceObjectId: string | undefined) =>
    ["identify-suggestions", sourceObjectId] as const,

  profiles: () => ["profiles"] as const,
  mySessions: () => ["me-sessions"] as const,
  activePlayers: (owner: string) => ["active-players", owner] as const,
  myActivity: () => ["me-activity"] as const,
  restrictions: () => ["restrictions"] as const,
  featureSettings: () => ["feature-settings"] as const,
  desktopStatus: () => ["desktop-status"] as const,

  admin: {
    connections: () => ["admin-conns"] as const,
    sources: () => ["admin-sources"] as const,
    providers: () => ["admin-providers"] as const,
    relay: () => ["admin-relay"] as const,
    metrics: () => ["admin-metrics"] as const,
    cast: () => ["admin-cast"] as const,
    transcode: () => ["admin-transcode"] as const,
    users: () => ["admin-users"] as const,
    /** Under `users()`, so refreshing the list refreshes every user page too. */
    user: (id: string) => ["admin-users", id] as const,
    userPart: (id: string, part: "sessions" | "profiles" | "activity" | "permissions") => ["admin-users", id, part] as const,
    libraryStats: () => ["admin-library-stats"] as const,
    dashboard: (range: string) => ["admin-dashboard", range] as const,
    nowPlaying: () => ["admin-now-playing"] as const,
    jobs: () => ["admin-jobs"] as const,
    activity: (libraryId?: string) => ["admin-activity", libraryId ?? "all"] as const,
  },
} as const;

/** Invalidate catalog membership, homes and full lists (optionally including pending). */
export function invalidateMediaHomes(qc: QueryClient, includePending = false): Promise<void[]> {
  const keys: QueryKey[] = [
    queryKeys.watchHomeAll(),
    queryKeys.listenHomeAll(),
    queryKeys.readHomeAll(),
    queryKeys.browseLibrariesAll(),
    queryKeys.lists(),
    ["movies"],
  ];
  if (includePending) keys.push(queryKeys.pending());
  return Promise.all(keys.map((queryKey) => qc.invalidateQueries({ queryKey })));
}

export function invalidateStorage(qc: QueryClient) {
  return Promise.all([
    qc.invalidateQueries({ queryKey: queryKeys.admin.sources() }),
    qc.invalidateQueries({ queryKey: queryKeys.admin.libraryStats() }),
  ]);
}

export function invalidateScanResults(qc: QueryClient) {
  return Promise.all([invalidateStorage(qc), qc.invalidateQueries({ queryKey: queryKeys.pending() })]);
}

/**
 * Run an async UI action and guarantee errors are never swallowed silently.
 * Pass `setError` inside a Dialog to show the error inline; omit it to surface a toast.
 */
export async function runAction<T>(
  action: () => Promise<T>,
  opts?: {
    setError?: (msg: string | null) => void;
    successMessage?: string | ((result: T) => string);
    onSuccess?: (result: T) => void | Promise<void>;
  }
): Promise<T | undefined> {
  opts?.setError?.(null);
  try {
    const result = await action();
    if (opts?.successMessage) {
      const msg =
        typeof opts.successMessage === "function"
          ? opts.successMessage(result)
          : opts.successMessage;
      toast(msg);
    }
    await opts?.onSuccess?.(result);
    return result;
  } catch (err) {
    const msg = errorText(err);
    if (opts?.setError) {
      opts.setError(msg);
    } else {
      toast(msg, "error");
    }
    return undefined;
  }
}

export interface AppMutationOptions<TData, TVariables>
  extends Omit<UseMutationOptions<TData, Error, TVariables>, "onError" | "onSuccess"> {
  /** Query keys to invalidate after the mutation succeeds. */
  invalidate?: QueryKey[] | ((data: TData, variables: TVariables) => QueryKey[]);
  /** Optional success toast text. */
  successMessage?: string | ((data: TData, variables: TVariables) => string);
  /** Runs after invalidation succeeds. */
  onSuccess?: (data: TData, variables: TVariables) => void | Promise<void>;
  /**
   * Custom error handler (e.g. writing into a Dialog's `error` state).
   * When omitted, errors are automatically surfaced via `toast.error(errorText(err))`.
   */
  onError?: (message: string, raw: unknown, variables: TVariables) => void;
}

/**
 * Standard mutation hook for Prism screens. Guarantees every failed mutation surfaces its error
 * (via `onError` for inline dialog errors, or `toast.error` by default) and invalidates caches.
 */
export function useAppMutation<TData = unknown, TVariables = void>(
  options: AppMutationOptions<TData, TVariables>
) {
  const qc = useQueryClient();
  const { invalidate, successMessage, onSuccess, onError, ...rest } = options;
  return useMutation<TData, Error, TVariables>({
    ...rest,
    onSuccess: async (data, variables) => {
      if (invalidate) {
        const keys = typeof invalidate === "function" ? invalidate(data, variables) : invalidate;
        await Promise.all(keys.map((queryKey) => qc.invalidateQueries({ queryKey })));
      }
      if (successMessage) {
        const msg =
          typeof successMessage === "function" ? successMessage(data, variables) : successMessage;
        toast(msg);
      }
      await onSuccess?.(data, variables);
    },
    onError: (err, variables) => {
      const msg = errorText(err);
      if (onError) {
        onError(msg, err, variables);
      } else {
        toast(msg, "error");
      }
    },
  });
}

// ---- Domain Query Hooks -----------------------------------------------------------------------

export function useServerInfo(serverUrl: string) {
  return useQuery({
    queryKey: queryKeys.serverInfo(serverUrl),
    queryFn: () => prismClient.getInfo(),
    enabled: Boolean(serverUrl),
    retry: false,
  });
}

// A phone can still reach its LAN worker while the WebView reports no internet.
// Request the page anyway and retry on reconnect. Don't repeat a full timeout.
const catalogOptions = {
  networkMode: "always",
  refetchOnReconnect: true,
  retry: (failures: number, error: Error) => failures < 1 && error.name !== "TimeoutError",
} as const;

export function useLibraries(enabled = true) {
  return useQuery({
    ...catalogOptions,
    enabled,
    queryKey: queryKeys.libraries(),
    queryFn: () => prismClient.getLibraries(),
  });
}

export function useBrowseLibraries(scope: LibraryBrowseScope | null) {
  const server = useAuthStore((state) => state.serverUrl);
  const user = useAuthStore((state) => state.user?.id);
  const viewer = useRestrictions().data;
  // The LAN catalog can respond while restrictions are offline. Keep those results separate
  // from the main profile (null) until the worker confirms who's browsing.
  const profile = viewer ? viewer.profile_id ?? null : "pending";
  return useQuery({
    ...catalogOptions,
    queryKey: queryKeys.browseLibraries(scope, server, user, profile),
    queryFn: scope ? () => prismClient.getLibraries(scope) : skipToken,
    gcTime: viewer ? undefined : 0,
  });
}

export function useUploadTargets() {
  return useQuery({
    queryKey: queryKeys.uploadTargets(),
    queryFn: () => prismClient.listUploadTargets(),
    retry: false,
  });
}

const watchHomeQuery = (libraryId: string | null) =>
  queryOptions({ ...catalogOptions, queryKey: queryKeys.watchHome(libraryId), queryFn: () => prismClient.getWatchHome(libraryId ?? undefined) });
const listenHomeQuery = (libraryId: string | null) =>
  queryOptions({ queryKey: queryKeys.listenHome(libraryId), queryFn: () => prismClient.getListenHome(libraryId ?? undefined) });
const readHomeQuery = (libraryId: string | null) =>
  queryOptions({ queryKey: queryKeys.readHome(libraryId), queryFn: () => prismClient.getReadHome(libraryId ?? undefined) });

export function useWatchHome(libraryId: string | null) {
  return useQuery(watchHomeQuery(libraryId));
}

export function useListenHome(libraryId: string | null) {
  return useQuery(listenHomeQuery(libraryId));
}

/**
 * Loads the Watch, Listen and Read home pages (all libraries) into the cache while the app is
 * idle, so the first visit to a mode renders its shelves at once instead of loading them in.
 * Already cached ones are left alone.
 */
export function prefetchMediaHomes(qc: QueryClient) {
  const missing = <T>(o: { queryKey: QueryKey }) => qc.getQueryData<T>(o.queryKey) === undefined;
  if (missing(watchHomeQuery(null))) void qc.prefetchQuery(watchHomeQuery(null));
  if (missing(listenHomeQuery(null))) void qc.prefetchQuery(listenHomeQuery(null));
  if (missing(readHomeQuery(null))) void qc.prefetchQuery(readHomeQuery(null));
}

export function useArtist(name: string, libraryId: string | null) {
  return useQuery({
    queryKey: queryKeys.artist(name, libraryId),
    enabled: name.length > 0,
    queryFn: () => prismClient.getArtist(name, libraryId ?? undefined),
  });
}

/** Titles a page of a full list fetches. */
const LIST_PAGE = 200;
/** The most the worker sends at once: for pages that show or count a whole genre or podcast. */
export const LONG_PAGE = 1000;

const itemId = (item: MediaItemSummaryDto) => item.id;
const rowName = (row: ArtistSummaryDto | GenreSummaryDto) => row.name;

/** What decides whether a list's next page loads; see `MorePages`. */
export interface PagedList {
  hasNextPage: boolean;
  isFetchingNextPage: boolean;
  isFetchNextPageError: boolean;
  fetchNextPage: () => Promise<unknown>;
}

/** The rows of a list's pages. A title added between two pages moves the rest along; what comes twice shows once. */
export function joinPages<T>(pages: T[][], rowKey: (row: T) => string): T[] {
  const rows = new Map<string, T>();
  for (const row of pages.flat()) if (!rows.has(rowKey(row))) rows.set(rowKey(row), row);
  return [...rows.values()];
}

/** Where a list's next page starts. A short page is the last; so is one a worker from before paging repeats. */
export function nextOffset<T>(pages: T[][], size: number, rowKey: (row: T) => string): number | undefined {
  const last = pages[pages.length - 1] ?? [];
  const [row, first] = [last[0], pages[0]?.[0]];
  const repeats = pages.length > 1 && row && first && rowKey(row) === rowKey(first);
  return last.length === size && !repeats ? pages.length * size : undefined;
}

/**
 * A full list, a page at a time: `data` holds the rows loaded so far, and `MorePages` under them
 * fetches the next page as it nears.
 */
function useList<T>({ queryKey, fetchPage, rowKey, page = LIST_PAGE, enabled, options }: {
  options?: typeof catalogOptions;
  queryKey: QueryKey;
  fetchPage: (page: ListPage) => Promise<T[]>;
  rowKey: (row: T) => string;
  page?: number;
  enabled?: boolean;
}) {
  const select = useCallback((data: InfiniteData<T[]>) => joinPages(data.pages, rowKey), [rowKey]);
  return useInfiniteQuery({
    ...options,
    queryKey,
    initialPageParam: 0,
    queryFn: ({ pageParam }) => fetchPage({ offset: pageParam, limit: page }),
    getNextPageParam: (_last, pages) => nextOffset(pages, page, rowKey),
    select,
    enabled,
  });
}

export function useListenArtists(libraryId: string | null) {
  return useList({
    queryKey: queryKeys.listenArtists(libraryId),
    fetchPage: (page) => prismClient.listArtists({ libraryId: libraryId ?? undefined, ...page }),
    rowKey: rowName,
  });
}

export function useListenGenres(libraryId: string | null) {
  return useList({
    queryKey: queryKeys.listenGenres(libraryId),
    fetchPage: (page) => prismClient.listGenres({ libraryId: libraryId ?? undefined, ...page }),
    rowKey: rowName,
  });
}

/** Browse's albums, songs, audiobooks or podcast episodes; one genre's come in long pages. */
export function useListenItems(kind: ListenItemKind, { libraryId, genre = null }: { libraryId: string | null; genre?: string | null }) {
  return useList({
    queryKey: queryKeys.listenItems(kind, genre, libraryId),
    fetchPage: (page) => prismClient.listListenItems(kind, { libraryId: libraryId ?? undefined, genre: genre ?? undefined, ...page }),
    rowKey: itemId,
    page: genre ? LONG_PAGE : LIST_PAGE,
  });
}

export function usePodcastEpisodes(show: string) {
  return useList({
    queryKey: queryKeys.podcastEpisodes(show),
    fetchPage: (page) => prismClient.listPodcastEpisodes(show, page),
    rowKey: itemId,
    page: LONG_PAGE,
  });
}

/** Watch > Shows and > Podcasts, newest first. */
export function useWatchItems(kind: WatchItemKind, libraryId: string | null, enabled = true) {
  return useList({
    options: catalogOptions,
    queryKey: queryKeys.watchItems(kind, libraryId),
    fetchPage: (page) => prismClient.listWatchItems(kind, { libraryId: libraryId ?? undefined, ...page }),
    rowKey: itemId,
    enabled,
  });
}

/** Read's books, newest first; `format` null is all of them. */
export function useBooks(format: BookFormat | null, libraryId: string | null, enabled = true) {
  return useList({
    queryKey: queryKeys.books(format, libraryId),
    fetchPage: (page) => prismClient.listBooks({ libraryId: libraryId ?? undefined, format: format ?? undefined, ...page }),
    rowKey: itemId,
    enabled,
  });
}

/** Every show or audiobook at once, for a menu to pick one from. */
export function useAllTitles(kind: "series" | "audiobook", enabled: boolean) {
  return useQuery({
    queryKey: queryKeys.allTitles(kind),
    enabled,
    queryFn: async () => {
      const titles = new Map<string, MediaItemSummaryDto>();
      for (;;) {
        const page = { offset: titles.size, limit: LONG_PAGE };
        const rows = kind === "series" ? await prismClient.listWatchItems(kind, page) : await prismClient.listListenItems(kind, page);
        for (const row of rows) titles.set(row.id, row);
        if (rows.length < LONG_PAGE || titles.size === page.offset) return [...titles.values()];
      }
    },
  });
}

export function useReadHome(libraryId: string | null) {
  return useQuery(readHomeQuery(libraryId));
}

export function usePendingItems(refetchInterval?: number) {
  return useQuery({
    queryKey: queryKeys.pending(),
    queryFn: () => prismClient.getPending(),
    refetchInterval,
  });
}

export function useItemDetail(id: string | null | undefined) {
  return useQuery({
    queryKey: queryKeys.itemDetail(id),
    enabled: !!id,
    queryFn: () => itemDetail(id!),
  });
}

/** The collections a title is part of ("Part of …" on its page). */
export function useItemCollections(id: string | null | undefined) {
  return useQuery({
    queryKey: ["item-collections", id] as const,
    enabled: !!id,
    queryFn: () => prismClient.getItemCollections(id!),
  });
}

/** Movies a page fetches. */
export const MOVIE_PAGE = 120;

/** Watch > Movies, a page at a time; the next page loads as the grid nears its end. */
export function useMovies(params: Omit<MovieBrowseParams, "offset" | "limit">) {
  return useInfiniteQuery({
    ...catalogOptions,
    queryKey: ["movies", params] as const,
    initialPageParam: 0,
    queryFn: ({ pageParam }) => prismClient.browseMovies({ ...params, offset: pageParam, limit: MOVIE_PAGE }),
    getNextPageParam: (last, pages) => {
      const loaded = pages.reduce((n, p) => n + p.items.length, 0);
      return loaded < last.total && last.items.length > 0 ? loaded : undefined;
    },
    placeholderData: (prev) => prev,
  });
}

export function useItemChildren(id: string | null | undefined) {
  return useQuery({
    queryKey: queryKeys.itemChildren(id),
    enabled: !!id,
    queryFn: () => prismClient.getItemChildren(id!),
  });
}

/** The aired episodes a show is missing (all its seasons the library holds). */
export function useMissingEpisodes(id: string | null | undefined) {
  return useQuery({
    queryKey: queryKeys.missingEpisodes(id),
    enabled: !!id,
    queryFn: () => prismClient.getMissingEpisodes(id!),
  });
}

export function useCollection(id: string) {
  return useQuery({
    queryKey: queryKeys.collection(id),
    queryFn: () => prismClient.getCollection(id),
  });
}

/** Every collection the viewer can see (theirs to fill included); `enabled` waits for a menu. */
export function useCollections(enabled = true) {
  return useQuery({
    ...catalogOptions,
    queryKey: queryKeys.collections(),
    queryFn: () => prismClient.listCollections(),
    enabled,
  });
}

/** After a collection changes: its page, the Collections tab and the Watch home row. */
export function invalidateCollections(qc: QueryClient, id?: string): Promise<unknown> {
  return Promise.all([
    qc.invalidateQueries({ queryKey: queryKeys.collections() }),
    qc.invalidateQueries({ queryKey: queryKeys.watchHomeAll() }),
    qc.invalidateQueries({ queryKey: ["item-collections"] }),
    ...(id ? [qc.invalidateQueries({ queryKey: queryKeys.collection(id) })] : []),
  ]);
}

export function usePlaylists(enabled = true) {
  return useQuery({
    queryKey: queryKeys.playlists(),
    enabled,
    queryFn: () => prismClient.listPlaylists(),
  });
}

export function usePlaylist(id: string) {
  return useQuery({
    queryKey: queryKeys.playlist(id),
    queryFn: () => prismClient.getPlaylist(id),
  });
}

export function useListeningStats(range: "week" | "month" | "year" | "all") {
  return useQuery({
    queryKey: queryKeys.listeningStats(range),
    queryFn: () => prismClient.getListeningStats(range),
  });
}

export function usePlayHistory() {
  return useQuery({
    queryKey: queryKeys.playHistory(),
    queryFn: () => prismClient.listHistory("track,audiobook,podcast_episode", 30),
  });
}

export function useBookshelves() {
  return useQuery({
    queryKey: queryKeys.bookshelves(),
    queryFn: () => prismClient.listBookshelves(),
  });
}

export function useBookshelf(shelfId: string | null) {
  return useQuery({
    queryKey: queryKeys.bookshelf(shelfId),
    enabled: !!shelfId,
    queryFn: () => prismClient.getBookshelf(shelfId!),
  });
}

export function useReadingGoals() {
  return useQuery({
    queryKey: queryKeys.readingGoals(),
    queryFn: () => prismClient.listReadingGoals(),
  });
}

export function useSeriesProgress() {
  return useQuery({
    queryKey: queryKeys.seriesProgress(),
    queryFn: () => prismClient.getSeriesProgress(),
  });
}

export function usePlaybackPreferences(enabled = true) {
  return useQuery({
    queryKey: queryKeys.playbackPreferences(),
    queryFn: () => prismClient.getPlaybackPreferences(),
    enabled,
    staleTime: 60_000,
  });
}

export function useIdentifySuggestions(sourceObjectId: string | undefined) {
  return useQuery({
    queryKey: queryKeys.identifySuggestions(sourceObjectId),
    queryFn: () => prismClient.getIdentifySuggestions(sourceObjectId!),
    enabled: !!sourceObjectId,
    refetchInterval: (query) => (query.state.data?.analysis_pending ? 1500 : false),
  });
}

export function useProfiles() {
  return useQuery({
    queryKey: queryKeys.profiles(),
    queryFn: () => prismClient.listProfiles(),
  });
}

export function useRestrictions() {
  // Asked only once signed in: before that it can only fail, and a failed answer would linger.
  const signedIn = useAuthStore((s) => Boolean(s.accessToken));
  return useQuery({
    queryKey: queryKeys.restrictions(),
    queryFn: () => prismClient.getRestrictions(),
    staleTime: 30_000,
    enabled: signedIn,
  });
}

export function useStorageConnections() {
  return useQuery({
    queryKey: queryKeys.admin.connections(),
    queryFn: () => prismClient.listStorageConnections(),
  });
}

/**
 * The import activity feed. A `jobs_changed` event refetches it (see App); the interval is a
 * fallback for a dropped event socket, quicker while something is happening.
 */
export function useActivity(libraryId?: string) {
  return useQuery({
    queryKey: queryKeys.admin.activity(libraryId),
    queryFn: () => prismClient.activity(libraryId),
    refetchInterval: (q) => {
      const s = q.state.data?.summary;
      return s && s.running + s.queued + s.waiting > 0 ? 5000 : 20000;
    },
  });
}

/** Background jobs, polled while `pollMs` is set (e.g. while a re-identify runs). */
export function useJobs(pollMs: number | false) {
  return useQuery({
    queryKey: queryKeys.admin.jobs(),
    queryFn: () => prismClient.listJobs(),
    enabled: pollMs !== false,
    refetchInterval: pollMs,
  });
}

export function useSources() {
  return useQuery({
    queryKey: queryKeys.admin.sources(),
    queryFn: () => prismClient.listSources(),
  });
}

export function useProviderSettings() {
  return useQuery({
    queryKey: queryKeys.admin.providers(),
    queryFn: () => prismClient.getProviderSettings(),
  });
}

export function useRelaySettings() {
  return useQuery({
    queryKey: queryKeys.admin.relay(),
    queryFn: () => prismClient.getRelaySettings(),
  });
}

export function useOfflineDevices() {
  return useQuery({
    queryKey: queryKeys.offlineDevices(),
    queryFn: () => prismClient.listOfflineDevices(),
  });
}

/** What a device should hold now (the server evaluates its rules). */
export function useOfflinePlan(deviceId: string | null) {
  return useQuery({
    queryKey: queryKeys.offlinePlan(deviceId),
    queryFn: () => prismClient.getOfflinePlan(deviceId!, { preview: true }),
    enabled: Boolean(deviceId),
  });
}

export function useCastConfig() {
  return useQuery({
    queryKey: queryKeys.admin.cast(),
    queryFn: () => prismClient.getCastConfig(),
  });
}

export function useTranscodeSettings() {
  return useQuery({
    queryKey: queryKeys.admin.transcode(),
    queryFn: () => prismClient.getTranscodeSettings(),
    retry: false,
  });
}

export function useMetricsSettings() {
  return useQuery({
    queryKey: queryKeys.admin.metrics(),
    queryFn: () => prismClient.getMetricsSettings(),
  });
}

/** Every library's files, size, items by kind and pending count (admins). */
export function useLibraryStats(pollMs: number | false = false) {
  return useQuery({
    queryKey: queryKeys.admin.libraryStats(),
    queryFn: () => prismClient.libraryStats(),
    refetchInterval: pollMs,
  });
}

/** The dashboard's numbers for a range, refreshed every minute. */
export function useDashboard(range: DashboardRange) {
  return useQuery({
    queryKey: queryKeys.admin.dashboard(range),
    queryFn: () => prismClient.dashboardSummary(range),
    refetchInterval: 60_000,
    placeholderData: (prev) => prev,
  });
}

/** Streams playing now, every 5 s. */
export function useNowPlaying() {
  return useQuery({
    queryKey: queryKeys.admin.nowPlaying(),
    queryFn: () => prismClient.nowPlaying(),
    refetchInterval: 5_000,
  });
}

/** Everyone, with when they were last seen and what they're playing (refreshed every 30 s). */
export function useUsers() {
  return useQuery({
    queryKey: queryKeys.admin.users(),
    queryFn: () => prismClient.listUsers(),
    refetchInterval: 30_000,
  });
}

export function useUser(id: string) {
  return useQuery({
    queryKey: queryKeys.admin.user(id),
    queryFn: () => prismClient.getUser(id),
    refetchInterval: 30_000,
  });
}

export function useUserSessions(id: string) {
  return useQuery({ queryKey: queryKeys.admin.userPart(id, "sessions"), queryFn: () => prismClient.listUserSessions(id) });
}

export function useUserProfiles(id: string) {
  return useQuery({ queryKey: queryKeys.admin.userPart(id, "profiles"), queryFn: () => prismClient.listUserProfiles(id) });
}

export function useUserActivity(id: string) {
  return useQuery({ queryKey: queryKeys.admin.userPart(id, "activity"), queryFn: () => prismClient.getUserActivity(id) });
}

export function useUserPermissions(id: string) {
  return useQuery({ queryKey: queryKeys.admin.userPart(id, "permissions"), queryFn: () => prismClient.getUserPermissions(id) });
}

export function useMySessions() {
  return useQuery({ queryKey: queryKeys.mySessions(), queryFn: () => prismClient.listMySessions() });
}

export function useActivePlayers(owner: string) {
  return useQuery({
    queryKey: queryKeys.activePlayers(owner),
    queryFn: ({ signal }) => prismClient.listActivePlayers(signal),
    networkMode: "always",
    gcTime: 0,
    retry: false,
    refetchInterval: (query) => {
      if (query.state.status === "error") return false;
      return query.state.data?.some((player) => player.controls?.status === "pending") ? 400 : 2000;
    },
  });
}

export function useControlPlayer(owner: string, playerId: string) {
  const client = useQueryClient();
  return useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async (request: ControlPlayerRequest) => {
      const controller = new AbortController();
      const timeout = window.setTimeout(() => controller.abort(), 8000);
      try {
        return await prismClient.controlPlayer(playerId, request, controller.signal);
      } finally {
        window.clearTimeout(timeout);
      }
    },
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.activePlayers(owner) }),
  });
}

export function useMyActivity() {
  return useQuery({ queryKey: queryKeys.myActivity(), queryFn: () => prismClient.getMyActivity() });
}

export function useFeatureSettings() {
  return useQuery({
    queryKey: queryKeys.featureSettings(),
    queryFn: () => prismClient.getFeatureSettings(),
  });
}

export function useSearch(q: string, tab: string | null) {
  const trimmed = q.trim();
  return useQuery({
    queryKey: queryKeys.search(trimmed, tab),
    queryFn: ({ signal }) => prismClient.search(trimmed, tab ?? undefined, signal),
    enabled: trimmed.length > 0,
    gcTime: 0,
  });
}

export function useTrickplay(vttId: string | null, spriteId: string | null) {
  const serverUrl = useAuthStore((state) => state.serverUrl);
  const signedInUser = useAuthStore((state) => state.accessToken ? state.user?.id : undefined);
  const restrictions = useRestrictions();
  const userId = restrictions.isSuccess ? signedInUser : undefined;
  return useQuery({
    queryKey: queryKeys.trickplay(serverUrl, userId, restrictions.data?.profile_id ?? null, vttId, spriteId),
    queryFn: userId && vttId && spriteId
      ? ({ signal }) => prismClient.getTrickplay(vttId, spriteId, signal)
      : skipToken,
    gcTime: 0,
    retry: false,
  });
}
