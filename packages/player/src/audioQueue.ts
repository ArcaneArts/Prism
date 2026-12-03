import type { ChapterDto } from "@prism/api-client";

export type RepeatMode = "off" | "all" | "one";

export interface LrcLine {
  timeMs: number;
  text: string;
}

export interface AudioQueueItem {
  id: string;
  title: string;
  subtitle?: string | null;
  authorOrArtist?: string | null;
  itemKind: string;
  posterArtifactId?: string | null;
  durationMs?: number | null;
  startPositionMs?: number;
}

export interface AudioQueueState {
  items: AudioQueueItem[];
  currentIndex: number;
  shuffle: boolean;
  repeat: RepeatMode;
}

export function clampPlaybackRate(rate: number): number {
  if (!Number.isFinite(rate)) return 1.0;
  return Math.min(3.0, Math.max(0.75, Math.round(rate * 100) / 100));
}

export function nextIndexInQueue(state: AudioQueueState): number | null {
  if (state.items.length === 0) return null;
  if (state.repeat === "one") return state.currentIndex;
  if (state.shuffle && state.items.length > 1) {
    return (state.currentIndex + 1 + Math.floor(Math.random() * (state.items.length - 1))) % state.items.length;
  }
  const next = state.currentIndex + 1;
  if (next < state.items.length) return next;
  return state.repeat === "all" ? 0 : null;
}

export function prevIndexInQueue(state: AudioQueueState): number | null {
  if (state.items.length === 0) return null;
  const prev = state.currentIndex - 1;
  if (prev >= 0) return prev;
  return state.repeat === "all" ? state.items.length - 1 : 0;
}

export function cycleRepeatMode(mode: RepeatMode): RepeatMode {
  if (mode === "off") return "all";
  if (mode === "all") return "one";
  return "off";
}

/**
 * Parses standard `.lrc` synced lyrics lines (`[mm:ss.xx] text`) into a sorted timeline.
 */
export function parseLrcLyrics(lrc: string): LrcLine[] {
  const lines: LrcLine[] = [];
  const regex = /\[(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?\]\s*(.*)/;
  for (const rawLine of lrc.split(/\r?\n/)) {
    const match = rawLine.trim().match(regex);
    if (!match) continue;
    const mins = parseInt(match[1] ?? "0", 10);
    const secs = parseInt(match[2] ?? "0", 10);
    const fracRaw = match[3] ?? "0";
    const fracMs =
      fracRaw.length === 3
        ? parseInt(fracRaw, 10)
        : fracRaw.length === 2
          ? parseInt(fracRaw, 10) * 10
          : parseInt(fracRaw, 10) * 100;
    const text = (match[4] ?? "").trim();
    if (text) {
      lines.push({ timeMs: mins * 60_000 + secs * 1000 + fracMs, text });
    }
  }
  return lines.sort((a, b) => a.timeMs - b.timeMs);
}

export function findActiveLyricIndex(lines: LrcLine[], positionMs: number): number {
  let idx = -1;
  for (let i = 0; i < lines.length; i++) {
    if ((lines[i]?.timeMs ?? Infinity) <= positionMs) {
      idx = i;
    } else {
      break;
    }
  }
  return idx;
}

export function findActiveChapter(
  chapters: ChapterDto[],
  positionMs: number
): ChapterDto | null {
  if (chapters.length === 0) return null;
  for (const ch of chapters) {
    if (positionMs >= ch.start_ms && positionMs < ch.end_ms) {
      return ch;
    }
  }
  return chapters[chapters.length - 1] ?? null;
}

export function formatDurationMs(ms: number): string {
  const totalSecs = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(totalSecs / 3600);
  const mins = Math.floor((totalSecs % 3600) / 60);
  const secs = totalSecs % 60;
  if (hours > 0) {
    return `${hours}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
  }
  return `${mins}:${String(secs).padStart(2, "0")}`;
}
