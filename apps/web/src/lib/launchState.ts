import type { AudioQueueItem } from "@prism/player";
import type { AudioSnapshot } from "./audioStore";
import type { DetailRoute } from "./detailStore";
import { MODES, type Mode } from "./navigation";

/**
 * Resume on launch. The app keeps what it shows and has open (mode, section, the pages over it, the
 * video or book in front, and the audio bar) for each profile, here and on the worker, and puts it
 * back on the next start: the video and audio paused a few seconds before where they stopped, the
 * book at its page. The worker's copy is for a device that has none of its own (a fresh install, a
 * cleared browser).
 */

/** How far back a video or audio that was playing starts again, so the last few seconds replay. */
export const RESUME_BACK_MS = 5_000;

/** The video or book that was open in front of the app. */
export type LaunchOpen =
  | { kind: "video"; itemId: string; title: string; positionMs: number; playing: boolean }
  | { kind: "book"; itemId: string; title: string };

export interface LaunchState {
  v: 1;
  mode: Mode;
  section: string;
  /** Detail pages over the section, innermost last. */
  pages: DetailRoute[];
  open: LaunchOpen | null;
  audio: AudioSnapshot | null;
  /** When it was saved (ISO 8601); the newer of two copies wins. */
  savedAt: string;
}

/** Whose state it is: one profile of one account on one server. */
export function launchOwner(serverUrl: string, userId: string, profileId: string | null): string {
  return `${serverUrl}|${userId}|${profileId ?? "main"}`;
}

const storageKey = (owner: string) => `prism_launch_v1:${owner}`;

/** Where a reopened video or audio starts: a little earlier if it was playing, else where it was. */
export function reopenAt(positionMs: number, playing: boolean): number {
  return Math.max(0, Math.floor(positionMs) - (playing ? RESUME_BACK_MS : 0));
}

/** The pages to keep: without the summaries they were opened with (refetched), at most ten. */
export function pagesToKeep(stack: readonly DetailRoute[]): DetailRoute[] {
  return stack.slice(-10).map((page) => {
    switch (page.kind) {
      case "item":
        return { kind: "item", id: page.id };
      case "artist":
        return { kind: "artist", name: page.name, libraryId: page.libraryId };
      case "genre":
        return { kind: "genre", name: page.name, libraryId: page.libraryId };
      case "library":
      case "user":
      case "collection":
        return { kind: page.kind, id: page.id };
      case "me":
        return { kind: "me" };
    }
  });
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown): v is string => typeof v === "string" && v.length > 0;

function page(raw: unknown): DetailRoute | null {
  if (!isObj(raw)) return null;
  const libraryId = raw.libraryId === null || typeof raw.libraryId === "string" ? (raw.libraryId as string | null) : null;
  switch (raw.kind) {
    case "item":
    case "library":
    case "user":
    case "collection":
      return str(raw.id) ? ({ kind: raw.kind, id: raw.id } as DetailRoute) : null;
    case "artist":
    case "genre":
      return str(raw.name) ? ({ kind: raw.kind, name: raw.name, libraryId } as DetailRoute) : null;
    case "me":
      return { kind: "me" };
    default:
      return null;
  }
}

function open(raw: unknown): LaunchOpen | null {
  if (!isObj(raw) || !str(raw.itemId)) return null;
  const title = typeof raw.title === "string" ? raw.title : "";
  if (raw.kind === "video") {
    const positionMs = typeof raw.positionMs === "number" && Number.isFinite(raw.positionMs) ? raw.positionMs : 0;
    return { kind: "video", itemId: raw.itemId, title, positionMs, playing: raw.playing !== false };
  }
  if (raw.kind === "book") return { kind: "book", itemId: raw.itemId, title };
  return null;
}

function audio(raw: unknown): AudioSnapshot | null {
  if (!isObj(raw) || !Array.isArray(raw.queue) || typeof raw.currentIndex !== "number") return null;
  const queue = raw.queue.filter((q): q is AudioQueueItem => isObj(q) && str(q.id) && typeof q.title === "string");
  if (queue.length !== raw.queue.length || !queue[raw.currentIndex]) return null;
  return {
    queue,
    currentIndex: raw.currentIndex,
    positionMs: typeof raw.positionMs === "number" ? raw.positionMs : 0,
    shuffle: raw.shuffle === true,
    repeat: raw.repeat === "all" || raw.repeat === "one" ? raw.repeat : "off",
    playbackRate: typeof raw.playbackRate === "number" ? raw.playbackRate : 1,
    playing: raw.playing !== false,
  };
}

/** A saved state, checked: anything malformed (an older or newer app's) is dropped, not trusted. */
export function readLaunchState(raw: unknown): LaunchState | null {
  if (!isObj(raw) || raw.v !== 1) return null;
  const def = MODES.find((m) => m.id === raw.mode);
  if (!def) return null;
  const section = str(raw.section) && def.sections.some((s) => s.id === raw.section) ? raw.section : def.sections[0]!.id;
  const pages = Array.isArray(raw.pages) ? raw.pages.map(page).filter((p): p is DetailRoute => p !== null) : [];
  return {
    v: 1,
    mode: def.id,
    section,
    pages,
    open: open(raw.open),
    audio: audio(raw.audio),
    savedAt: str(raw.savedAt) && Number.isFinite(Date.parse(raw.savedAt)) ? raw.savedAt : new Date(0).toISOString(),
  };
}

export function loadLocalLaunch(owner: string): LaunchState | null {
  try {
    const raw = localStorage.getItem(storageKey(owner));
    return raw ? readLaunchState(JSON.parse(raw)) : null;
  } catch {
    return null;
  }
}

export function saveLocalLaunch(owner: string, state: LaunchState): void {
  try {
    localStorage.setItem(storageKey(owner), JSON.stringify(state));
  } catch {
    // Storage full or blocked: the worker's copy still has it.
  }
}

/** Under the worker's limit (64 KiB), with room to spare: a long queue is cut down around its current entry. */
export const LAUNCH_STATE_MAX_BYTES = 60_000;

export function fitLaunchState(state: LaunchState, maxBytes = LAUNCH_STATE_MAX_BYTES): LaunchState {
  let fitted = state;
  while (JSON.stringify(fitted).length > maxBytes) {
    const audio = fitted.audio;
    if (audio && audio.queue.length > 1) {
      const keep = Math.max(1, Math.floor(audio.queue.length / 2));
      const from = Math.max(0, Math.min(audio.currentIndex - Math.floor(keep / 2), audio.queue.length - keep));
      fitted = {
        ...fitted,
        audio: { ...audio, queue: audio.queue.slice(from, from + keep), currentIndex: audio.currentIndex - from },
      };
    } else if (fitted.pages.length > 0) {
      fitted = { ...fitted, pages: fitted.pages.slice(1) };
    } else {
      return { ...fitted, audio: null };
    }
  }
  return fitted;
}
