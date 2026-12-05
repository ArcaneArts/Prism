import { create } from "zustand";
import type { ArtistSummaryDto, MediaItemSummaryDto } from "@prism/api-client";

/**
 * A detail page pushed over the current section. `item` covers shows, movies, podcasts, albums and
 * audiobooks; an episode, season or track opens its show or album.
 */
export type DetailRoute =
  | { kind: "item"; id: string; seed?: MediaItemSummaryDto }
  | { kind: "artist"; name: string; libraryId: string | null; seed?: ArtistSummaryDto }
  | { kind: "genre"; name: string; libraryId: string | null };

type Entry = DetailRoute & { scrollY?: number };

interface DetailState {
  /** Pages over the section's root, innermost last. Empty on the root. */
  stack: Entry[];
  /** Direction of the last change, for the enter animation. */
  dir: "forward" | "back";
  /** Root scroll position to restore when the stack empties. */
  rootScrollY: number;
  /** The open page's artwork color; tints the app while the page shows. */
  accent: { color: string; on: string } | null;
  setAccent: (accent: { color: string; on: string } | null) => void;
  push: (route: DetailRoute) => void;
  pop: () => void;
  /** Back to the section root (sidebar click, mode switch). */
  clear: () => void;
}

const restoreScroll = (y: number) =>
  requestAnimationFrame(() => requestAnimationFrame(() => window.scrollTo({ top: y })));

export const useDetailStore = create<DetailState>((set, get) => ({
  stack: [],
  dir: "forward",
  rootScrollY: 0,
  accent: null,
  setAccent: (accent) => set({ accent }),
  push: (route) => {
    const { stack, rootScrollY } = get();
    const y = window.scrollY;
    const covered = stack.length > 0 ? [...stack.slice(0, -1), { ...stack[stack.length - 1]!, scrollY: y }] : stack;
    set({ stack: [...covered, route], dir: "forward", rootScrollY: stack.length === 0 ? y : rootScrollY });
    window.scrollTo({ top: 0 });
  },
  pop: () => {
    const { stack, rootScrollY } = get();
    if (stack.length === 0) return;
    const rest = stack.slice(0, -1);
    set({ stack: rest, dir: "back" });
    restoreScroll(rest.length > 0 ? (rest[rest.length - 1]!.scrollY ?? 0) : rootScrollY);
  },
  clear: () => {
    const { stack, rootScrollY } = get();
    if (stack.length === 0) return;
    set({ stack: [], dir: "back", accent: null });
    restoreScroll(rootScrollY);
  },
}));

/** Opens a title's page: a show, movie, podcast, album or audiobook (or the one an episode/track belongs to). */
export const openTitle = (item: MediaItemSummaryDto) => useDetailStore.getState().push({ kind: "item", id: item.id, seed: item });
export const openArtist = (name: string, libraryId: string | null, seed?: ArtistSummaryDto) =>
  useDetailStore.getState().push({ kind: "artist", name, libraryId, seed });
export const openGenre = (name: string, libraryId: string | null) => useDetailStore.getState().push({ kind: "genre", name, libraryId });
