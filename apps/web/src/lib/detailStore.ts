import { create } from "zustand";
import type { ArtistSummaryDto, MediaItemSummaryDto } from "@prism/api-client";
import { pageTransition } from "./pageTransition";

/**
 * A detail page pushed over the current section. `item` covers shows, movies, podcasts, albums and
 * audiobooks; an episode, season or track opens its show or album.
 */
export type DetailRoute =
  | { kind: "item"; id: string; seed?: MediaItemSummaryDto }
  | { kind: "artist"; name: string; libraryId: string | null; seed?: ArtistSummaryDto }
  | { kind: "genre"; name: string; libraryId: string | null }
  /** Admin: a library's page (its stats and storage) and a user's page. */
  | { kind: "library"; id: string }
  | { kind: "user"; id: string }
  /** A collection: its cover, its titles, and (for its owner or an admin) editing. */
  | { kind: "collection"; id: string }
  /** Your own profile: picture, password, devices and activity. */
  | { kind: "me" };

type Entry = DetailRoute & { scrollY?: number };

interface DetailState {
  /** Pages over the section's root, innermost last. Empty on the root. */
  stack: Entry[];
  /** Root scroll position to restore when the stack empties. */
  rootScrollY: number;
  /** The open page's artwork color; tints the app while the page shows. */
  accent: { color: string; on: string } | null;
  setAccent: (accent: { color: string; on: string } | null) => void;
  push: (route: DetailRoute) => void;
  pop: () => void;
  /** Swaps the top page for another without moving (a title re-filed under a new id). */
  replaceTop: (route: DetailRoute) => void;
  /** Back to the section root (sidebar click, mode switch); `restore` its scroll position. */
  clear: (restore?: boolean) => void;
}

/**
 * Scrolls once the section underneath has rendered: right after the commit (before the frame the
 * page transition animates from), and again a frame later in case layout was still settling.
 */
const restoreScroll = (y: number) => {
  queueMicrotask(() => {
    window.scrollTo({ top: y });
    // Revealing the retained Watch grid restarts its stagger. A scrolled return can land
    // halfway through that first batch while its cards are still transparent.
    if (y <= 0 || useDetailStore.getState().stack.length) return;
    const grid = document.querySelector("[data-watch-grid].prism-stagger");
    if (!grid) return;
    for (let i = 0; i < Math.min(18, grid.children.length); i++) {
      for (const animation of grid.children[i]!.getAnimations()) {
        if (animation instanceof CSSAnimation && animation.animationName === "prism-item-in") animation.finish();
      }
    }
  });
  requestAnimationFrame(() => requestAnimationFrame(() => window.scrollTo({ top: y })));
};

/** A retained Watch poster grid is already laid out underneath the final detail page on phones. */
function shouldSkipFinalWatchGridBack() {
  const { stack, rootScrollY } = useDetailStore.getState();
  if (stack.length !== 1 || rootScrollY <= 0) return false;
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  if (!window.matchMedia("(max-width: 767px)").matches && !window.matchMedia("(pointer: coarse)").matches) return false;
  return document.querySelector("[data-watch-grid]") !== null;
}

export const useDetailStore = create<DetailState>((set, get) => ({
  stack: [],
  rootScrollY: 0,
  accent: null,
  setAccent: (accent) => set({ accent }),
  push: (route) => {
    const { stack, rootScrollY } = get();
    const y = window.scrollY;
    const covered = stack.length > 0 ? [...stack.slice(0, -1), { ...stack[stack.length - 1]!, scrollY: y }] : stack;
    set({ stack: [...covered, route], rootScrollY: stack.length === 0 ? y : rootScrollY });
    window.scrollTo({ top: 0 });
  },
  pop: () => {
    const { stack, rootScrollY } = get();
    if (stack.length === 0) return;
    const rest = stack.slice(0, -1);
    set({ stack: rest, ...(rest.length === 0 && { accent: null }) });
    restoreScroll(rest.length > 0 ? (rest[rest.length - 1]!.scrollY ?? 0) : rootScrollY);
  },
  replaceTop: (route) => {
    const { stack } = get();
    if (stack.length === 0) return;
    set({ stack: [...stack.slice(0, -1), route] });
  },
  clear: (restore = true) => {
    const { stack, rootScrollY } = get();
    if (stack.length === 0) return;
    set({ stack: [], accent: null });
    if (restore) restoreScroll(rootScrollY);
  },
}));

const open = (route: DetailRoute) => pageTransition("forward", () => useDetailStore.getState().push(route));

/** Opens a title's page: a show, movie, podcast, album or audiobook (or the one an episode/track belongs to). */
export const openTitle = (item: MediaItemSummaryDto) => open({ kind: "item", id: item.id, seed: item });
export const openArtist = (name: string, libraryId: string | null, seed?: ArtistSummaryDto) =>
  open({ kind: "artist", name, libraryId, seed });
export const openGenre = (name: string, libraryId: string | null) => open({ kind: "genre", name, libraryId });

export const openLibrary = (id: string) => open({ kind: "library", id });
export const openUser = (id: string) => open({ kind: "user", id });
export const openCollection = (id: string) => open({ kind: "collection", id });
export const openMyProfile = () => open({ kind: "me" });

/** Leaves the top detail page, animating back. */
export const goBack = () => {
  if (useDetailStore.getState().stack.length > 0) {
    pageTransition("back", () => useDetailStore.getState().pop(), shouldSkipFinalWatchGridBack());
  }
};
