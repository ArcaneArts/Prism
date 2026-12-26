import { create } from "zustand";
import type { ChapterDto } from "@prism/api-client";
import {
  clampPlaybackRate,
  cycleRepeatMode,
  nextIndexInQueue,
  prevIndexInQueue,
  type AudioQueueItem,
  type RepeatMode,
} from "@prism/player";

interface AudioPlayerState {
  queue: AudioQueueItem[];
  currentIndex: number;
  isPlaying: boolean;
  positionMs: number;
  durationMs: number;
  playbackRate: number;
  skipSilence: boolean;
  shuffle: boolean;
  repeat: RepeatMode;
  sleepTimerEndAt: number | null;
  sleepEndOfChapter: boolean;
  expanded: boolean;
  chapters: ChapterDto[];
  lyricsLrc: string | null;
  /** Where the lyrics came from: `file` (embedded or a `.lrc` beside the track) or `lrclib`. */
  lyricsSource: string | null;
  seekRequestMs: number | null;

  playQueue: (items: AudioQueueItem[], startIndex?: number) => void;
  enqueue: (item: AudioQueueItem) => void;
  playFromVideoHandoff: (itemId: string, title: string, positionMs: number) => void;
  setPlaying: (playing: boolean) => void;
  togglePlay: () => void;
  /** Where `next` goes, or null at the end. Stays the same until the queue changes or moves on. */
  upNext: () => number | null;
  next: () => void;
  finish: () => void;
  prev: () => void;
  selectIndex: (index: number) => void;
  setPositionMs: (ms: number) => void;
  setDurationMs: (ms: number) => void;
  requestSeekMs: (ms: number) => void;
  clearSeekRequest: () => void;
  setPlaybackRate: (rate: number) => void;
  setSkipSilence: (enabled: boolean) => void;
  toggleShuffle: () => void;
  cycleRepeat: () => void;
  setSleepTimerMinutes: (minutes: number | null) => void;
  setSleepEndOfChapter: (enabled: boolean) => void;
  setExpanded: (expanded: boolean) => void;
  setItemMetadata: (chapters: ChapterDto[], lyricsLrc: string | null, lyricsSource?: string | null) => void;
  stop: () => void;
}

/**
 * Where a queue entry starts when it becomes current. Music always starts from the top (a song is
 * not a movie); audiobooks and podcast episodes resume.
 */
export function startOf(item: AudioQueueItem | undefined): number {
  if (!item || item.itemKind === "track") return 0;
  return item.startPositionMs ?? 0;
}

const fromTop = (items: AudioQueueItem[]) =>
  items.map((i) => (i.itemKind === "track" && i.startPositionMs ? { ...i, startPositionMs: 0 } : i));

let chosen: { queue: AudioQueueItem[]; from: number; shuffle: boolean; repeat: RepeatMode; index: number | null } | null = null;

export const useAudioStore = create<AudioPlayerState>((set, get) => ({
  queue: [],
  currentIndex: -1,
  isPlaying: false,
  positionMs: 0,
  durationMs: 0,
  playbackRate: 1.0,
  skipSilence: false,
  shuffle: false,
  repeat: "off",
  sleepTimerEndAt: null,
  sleepEndOfChapter: false,
  expanded: false,
  chapters: [],
  lyricsLrc: null,
  lyricsSource: null,
  seekRequestMs: null,

  playQueue(items, startIndex = 0) {
    if (items.length === 0) return;
    const queue = fromTop(items);
    const idx = Math.max(0, Math.min(startIndex, queue.length - 1));
    const item = queue[idx];
    set({
      queue,
      currentIndex: idx,
      isPlaying: true,
      positionMs: startOf(item),
      durationMs: item?.durationMs ?? 0,
      playbackRate: 1.0,
      skipSilence: false,
      chapters: [],
      lyricsLrc: null,
      lyricsSource: null,
      seekRequestMs: null,
    });
  },

  enqueue(item) {
    const state = get();
    if (state.queue.length === 0) {
      state.playQueue([item], 0);
      return;
    }
    set({ queue: [...state.queue, ...fromTop([item])] });
  },

  playFromVideoHandoff(itemId, title, positionMs) {
    get().playQueue(
      [
        {
          id: itemId,
          title,
          subtitle: "Background Audio",
          itemKind: "podcast_episode",
          startPositionMs: positionMs,
        },
      ],
      0
    );
  },

  setPlaying(isPlaying) {
    set({ isPlaying });
  },

  togglePlay() {
    set((s) => ({ isPlaying: !s.isPlaying }));
  },

  upNext() {
    const { queue, currentIndex, shuffle, repeat } = get();
    // A shuffled choice is made once, so the player can open that song early.
    if (chosen?.queue !== queue || chosen.from !== currentIndex || chosen.shuffle !== shuffle || chosen.repeat !== repeat) {
      chosen = { queue, from: currentIndex, shuffle, repeat, index: nextIndexInQueue({ items: queue, currentIndex, shuffle, repeat }) };
    }
    return chosen.index;
  },

  next() {
    const s = get();
    const nextIdx = s.upNext();
    chosen = null;
    if (nextIdx === null) {
      set({ isPlaying: false });
      return;
    }
    const item = s.queue[nextIdx];
    set({
      currentIndex: nextIdx,
      isPlaying: true,
      positionMs: startOf(item),
      durationMs: item?.durationMs ?? 0,
      playbackRate: 1.0,
      skipSilence: false,
      chapters: [],
      lyricsLrc: null,
      lyricsSource: null,
      seekRequestMs: null,
    });
  },

  /** The current title played to its end: it starts over when the queue, or Play, comes back to it. */
  finish() {
    set((s) => ({
      queue: s.queue.map((item, i) => (i === s.currentIndex ? { ...item, startPositionMs: 0 } : item)),
      positionMs: 0,
    }));
    get().next();
  },

  prev() {
    const s = get();
    if (s.positionMs > 4000) {
      set({ seekRequestMs: 0, positionMs: 0 });
      return;
    }
    const prevIdx = prevIndexInQueue({
      items: s.queue,
      currentIndex: s.currentIndex,
      shuffle: s.shuffle,
      repeat: s.repeat,
    });
    if (prevIdx === null) return;
    const item = s.queue[prevIdx];
    set({
      currentIndex: prevIdx,
      isPlaying: true,
      positionMs: startOf(item),
      durationMs: item?.durationMs ?? 0,
      playbackRate: 1.0,
      skipSilence: false,
      chapters: [],
      lyricsLrc: null,
      lyricsSource: null,
      seekRequestMs: null,
    });
  },

  selectIndex(index) {
    const s = get();
    if (index < 0 || index >= s.queue.length) return;
    const item = s.queue[index];
    set({
      currentIndex: index,
      isPlaying: true,
      positionMs: startOf(item),
      durationMs: item?.durationMs ?? 0,
      playbackRate: 1.0,
      skipSilence: false,
      chapters: [],
      lyricsLrc: null,
      lyricsSource: null,
      seekRequestMs: null,
    });
  },

  setPositionMs(positionMs) {
    set({ positionMs });
  },

  setDurationMs(durationMs) {
    set({ durationMs });
  },

  requestSeekMs(ms) {
    set({ seekRequestMs: Math.max(0, ms), positionMs: Math.max(0, ms) });
  },

  clearSeekRequest() {
    set({ seekRequestMs: null });
  },

  setPlaybackRate(rate) {
    set({ playbackRate: clampPlaybackRate(rate) });
  },

  setSkipSilence(skipSilence) {
    set({ skipSilence });
  },

  toggleShuffle() {
    set((s) => ({ shuffle: !s.shuffle }));
  },

  cycleRepeat() {
    set((s) => ({ repeat: cycleRepeatMode(s.repeat) }));
  },

  setSleepTimerMinutes(minutes) {
    set({
      sleepTimerEndAt: minutes && minutes > 0 ? Date.now() + minutes * 60_000 : null,
      sleepEndOfChapter: false,
    });
  },

  setSleepEndOfChapter(sleepEndOfChapter) {
    set({
      sleepEndOfChapter,
      sleepTimerEndAt: sleepEndOfChapter ? null : get().sleepTimerEndAt,
    });
  },

  setExpanded(expanded) {
    set({ expanded });
  },

  setItemMetadata(chapters, lyricsLrc, lyricsSource = null) {
    set({ chapters, lyricsLrc, lyricsSource });
  },

  stop() {
    forgetAudioResume();
    set({
      queue: [],
      currentIndex: -1,
      isPlaying: false,
      positionMs: 0,
      durationMs: 0,
      expanded: false,
      chapters: [],
      lyricsLrc: null,
      lyricsSource: null,
      seekRequestMs: null,
      sleepTimerEndAt: null,
      sleepEndOfChapter: false,
      skipSilence: false,
    });
  },
}));

// ---- Resume on launch ---------------------------------------------------------------------------

/** The audio bar as the app left it: the queue and where the current entry was. */
export interface AudioSnapshot {
  queue: AudioQueueItem[];
  currentIndex: number;
  positionMs: number;
  shuffle: boolean;
  repeat: RepeatMode;
  playbackRate: number;
  /** Whether it was playing; a paused spot comes back where it was, a playing one a little earlier. */
  playing?: boolean;
}

/** The most queue entries a snapshot keeps (around the current one), so it stays small. */
const SNAPSHOT_QUEUE_MAX = 200;

/** The bar's queue and spot for the launch state, or `null` when nothing is queued. */
export function audioSnapshot(s: AudioPlayerState = useAudioStore.getState()): AudioSnapshot | null {
  if (!s.queue[s.currentIndex]) return null;
  const from = Math.max(0, Math.min(s.currentIndex - SNAPSHOT_QUEUE_MAX / 2, s.queue.length - SNAPSHOT_QUEUE_MAX));
  return {
    queue: s.queue.slice(from, from + SNAPSHOT_QUEUE_MAX),
    currentIndex: s.currentIndex - from,
    positionMs: Math.floor(s.positionMs),
    shuffle: s.shuffle,
    repeat: s.repeat,
    playbackRate: s.playbackRate,
    playing: s.isPlaying,
  };
}

/**
 * Brings the bar back paused `backMs` before where it stopped (music included), so pressing play
 * picks up just before the spot. `null` empties it (a profile with nothing queued).
 */
export function restoreAudio(snapshot: AudioSnapshot | null, backMs = 0) {
  const current = snapshot?.queue?.[snapshot.currentIndex];
  if (!snapshot || !current) {
    if (useAudioStore.getState().queue.length > 0) useAudioStore.getState().stop();
    return;
  }
  const at = Math.max(0, Math.floor(snapshot.positionMs) - backMs);
  useAudioStore.setState({
    queue: snapshot.queue,
    currentIndex: snapshot.currentIndex,
    isPlaying: false,
    positionMs: at,
    durationMs: current.durationMs ?? 0,
    shuffle: Boolean(snapshot.shuffle),
    repeat: snapshot.repeat ?? "off",
    playbackRate: clampPlaybackRate(snapshot.playbackRate ?? 1),
    chapters: [],
    lyricsLrc: null,
    lyricsSource: null,
    seekRequestMs: null,
  });
}

/** Before launch states (Phase 6), one audio spot was kept for the whole browser. */
const LEGACY_RESUME_KEY = "prism_audio_resume_v1";

/** The spot an older version saved, once, for the first launch state; then it's gone. */
export function takeLegacyAudioSnapshot(): AudioSnapshot | null {
  try {
    const raw = localStorage.getItem(LEGACY_RESUME_KEY);
    localStorage.removeItem(LEGACY_RESUME_KEY);
    const snapshot = raw ? (JSON.parse(raw) as AudioSnapshot) : null;
    return snapshot?.queue?.[snapshot.currentIndex] ? snapshot : null;
  } catch {
    return null;
  }
}

/** Drops the older version's saved spot (the bar was closed). */
export function forgetAudioResume() {
  try {
    localStorage.removeItem(LEGACY_RESUME_KEY);
  } catch {
    // storage unavailable; nothing was saved either
  }
}
