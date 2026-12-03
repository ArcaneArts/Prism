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
  shuffle: boolean;
  repeat: RepeatMode;
  sleepTimerEndAt: number | null;
  sleepEndOfChapter: boolean;
  expanded: boolean;
  chapters: ChapterDto[];
  lyricsLrc: string | null;
  activeChapterFileId: string | null;
  seekRequestMs: number | null;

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
  toggleShuffle: () => void;
  cycleRepeat: () => void;
  setSleepTimerMinutes: (minutes: number | null) => void;
  setSleepEndOfChapter: (enabled: boolean) => void;
  setExpanded: (expanded: boolean) => void;
  setItemMetadata: (chapters: ChapterDto[], lyricsLrc: string | null) => void;
  setActiveChapterFileId: (fileId: string | null) => void;
  stop: () => void;
}

export const useAudioStore = create<AudioPlayerState>((set, get) => ({
  queue: [],
  currentIndex: -1,
  isPlaying: false,
  positionMs: 0,
  durationMs: 0,
  playbackRate: 1.0,
  shuffle: false,
  repeat: "off",
  sleepTimerEndAt: null,
  sleepEndOfChapter: false,
  expanded: false,
  chapters: [],
  lyricsLrc: null,
  activeChapterFileId: null,
  seekRequestMs: null,

  playQueue(items, startIndex = 0) {
    if (items.length === 0) return;
    const idx = Math.max(0, Math.min(startIndex, items.length - 1));
    const item = items[idx];
    set({
      queue: items,
      currentIndex: idx,
      isPlaying: true,
      positionMs: item?.startPositionMs ?? 0,
      durationMs: item?.durationMs ?? 0,
      chapters: [],
      lyricsLrc: null,
      activeChapterFileId: null,
      seekRequestMs: item?.startPositionMs ?? null,
    });
  },

  enqueue(item) {
    const state = get();
    if (state.queue.length === 0) {
      state.playQueue([item], 0);
      return;
    }
    set({ queue: [...state.queue, item] });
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
      positionMs: item?.startPositionMs ?? 0,
      durationMs: item?.durationMs ?? 0,
      chapters: [],
      lyricsLrc: null,
      activeChapterFileId: null,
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
      positionMs: item?.startPositionMs ?? 0,
      durationMs: item?.durationMs ?? 0,
      chapters: [],
      lyricsLrc: null,
      activeChapterFileId: null,
    });
  },

  selectIndex(index) {
    const s = get();
    if (index < 0 || index >= s.queue.length) return;
    const item = s.queue[index];
    set({
      currentIndex: index,
      isPlaying: true,
      positionMs: item?.startPositionMs ?? 0,
      durationMs: item?.durationMs ?? 0,
      chapters: [],
      lyricsLrc: null,
      activeChapterFileId: null,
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

  setItemMetadata(chapters, lyricsLrc) {
    set({ chapters, lyricsLrc });
  },

  setActiveChapterFileId(activeChapterFileId) {
    set({ activeChapterFileId });
  },

  stop() {
    set({
      queue: [],
      currentIndex: -1,
      isPlaying: false,
      positionMs: 0,
      durationMs: 0,
      expanded: false,
      chapters: [],
      lyricsLrc: null,
      activeChapterFileId: null,
      sleepTimerEndAt: null,
      sleepEndOfChapter: false,
    });
  },
}));
