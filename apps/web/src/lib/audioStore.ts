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
  activeChapterFileId: string | null;
  seekRequestMs: number | null;
  /** One-shot start of the current entry after a relaunch (see `restoreResume`). */
  resumeAtMs: number | null;

  playQueue: (items: AudioQueueItem[], startIndex?: number) => void;
  enqueue: (item: AudioQueueItem) => void;
  playFromVideoHandoff: (itemId: string, title: string, positionMs: number) => void;
  setPlaying: (playing: boolean) => void;
  togglePlay: () => void;
  next: () => void;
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
  setActiveChapterFileId: (fileId: string | null) => void;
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
  activeChapterFileId: null,
  seekRequestMs: null,
  resumeAtMs: null,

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
      activeChapterFileId: null,
      resumeAtMs: null,
      seekRequestMs: startOf(item) || null,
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

  next() {
    const s = get();
    const nextIdx = nextIndexInQueue({
      items: s.queue,
      currentIndex: s.currentIndex,
      shuffle: s.shuffle,
      repeat: s.repeat,
    });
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
      activeChapterFileId: null,
      resumeAtMs: null,
    });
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
      activeChapterFileId: null,
      resumeAtMs: null,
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
      activeChapterFileId: null,
      resumeAtMs: null,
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

  setActiveChapterFileId(activeChapterFileId) {
    set({ activeChapterFileId });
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
      activeChapterFileId: null,
      resumeAtMs: null,
      sleepTimerEndAt: null,
      sleepEndOfChapter: false,
      skipSilence: false,
    });
  },
}));

// ---- Resume on launch ---------------------------------------------------------------------------

const RESUME_KEY = "prism_audio_resume_v1";

interface ResumeSnapshot {
  queue: AudioQueueItem[];
  currentIndex: number;
  positionMs: number;
  shuffle: boolean;
  repeat: RepeatMode;
  playbackRate: number;
}

/** Drops the saved spot: the bar was closed, or a video became the last thing played. */
export function forgetAudioResume() {
  try {
    localStorage.removeItem(RESUME_KEY);
  } catch {
    // storage unavailable; nothing was saved either
  }
}

function saveResume(s: AudioPlayerState) {
  if (!s.queue[s.currentIndex]) return;
  const snapshot: ResumeSnapshot = {
    queue: s.queue,
    currentIndex: s.currentIndex,
    positionMs: Math.floor(s.positionMs),
    shuffle: s.shuffle,
    repeat: s.repeat,
    playbackRate: s.playbackRate,
  };
  try {
    localStorage.setItem(RESUME_KEY, JSON.stringify(snapshot));
  } catch {
    // storage full or unavailable: the app just opens without the bar
  }
}

/**
 * Opening the app after listening brings the bar back paused where it stopped, so play carries on
 * from there. The spot is saved while audio is current (every few seconds and on each change of
 * track or play state) and forgotten when the bar is closed or a video plays.
 */
function restoreResume() {
  let snapshot: ResumeSnapshot | null = null;
  try {
    const raw = localStorage.getItem(RESUME_KEY);
    snapshot = raw ? (JSON.parse(raw) as ResumeSnapshot) : null;
  } catch {
    snapshot = null;
  }
  const current = snapshot?.queue?.[snapshot.currentIndex];
  if (!snapshot || !current) return;
  useAudioStore.setState({
    queue: snapshot.queue,
    // The current entry picks up at the saved spot, music included.
    resumeAtMs: snapshot.positionMs,
    currentIndex: snapshot.currentIndex,
    isPlaying: false,
    positionMs: snapshot.positionMs,
    durationMs: current.durationMs ?? 0,
    shuffle: Boolean(snapshot.shuffle),
    repeat: snapshot.repeat ?? "off",
    playbackRate: clampPlaybackRate(snapshot.playbackRate ?? 1),
  });
}

if (typeof window !== "undefined") {
  restoreResume();
  let lastSaved = 0;
  useAudioStore.subscribe((s, prev) => {
    const changed =
      s.currentIndex !== prev.currentIndex || s.queue !== prev.queue || s.isPlaying !== prev.isPlaying;
    const now = Date.now();
    if (!changed && now - lastSaved < 3000) return;
    if (!s.queue[s.currentIndex]) return;
    lastSaved = now;
    saveResume(s);
  });
  window.addEventListener("pagehide", () => saveResume(useAudioStore.getState()));
}
